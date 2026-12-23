//! Non-blocking raw socket DNS and HTTP/1.0 helpers bounded by a strict wall-clock deadline.

use std::net::Ipv4Addr;
use std::time::Instant;

struct Fd(libc::c_int);
impl Drop for Fd {
    fn drop(&mut self) {
        if self.0 >= 0 {
            unsafe {
                libc::close(self.0);
            }
        }
    }
}

#[inline]
fn remaining_ms(deadline: Instant) -> libc::c_int {
    let now = Instant::now();
    if now >= deadline {
        0
    } else {
        let ms = deadline.duration_since(now).as_millis();
        ms.min(libc::c_int::MAX as u128).max(1) as libc::c_int
    }
}

fn make_sockaddr_in(ip: Ipv4Addr, port: u16) -> libc::sockaddr_in {
    let mut sa: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    sa.sin_family = libc::AF_INET as libc::sa_family_t;
    sa.sin_port = port.to_be();
    sa.sin_addr = libc::in_addr {
        s_addr: u32::from_ne_bytes(ip.octets()),
    };
    sa
}

fn build_dns_a_query(host: &str, tx_id: u16, buf: &mut [u8; 512]) -> Option<usize> {
    let host = host.trim().trim_end_matches('.');
    if host.is_empty() || host.len() > 253 {
        return None;
    }
    buf[0..2].copy_from_slice(&tx_id.to_be_bytes());
    buf[2..4].copy_from_slice(&0x0100u16.to_be_bytes()); // RD=1
    buf[4..6].copy_from_slice(&1u16.to_be_bytes()); // QDCOUNT=1
    buf[6..12].fill(0);

    let mut pos = 12usize;
    for label in host.split('.') {
        let len = label.len();
        if len == 0 || len > 63 || pos + 1 + len + 5 > buf.len() {
            return None;
        }
        buf[pos] = len as u8;
        pos += 1;
        buf[pos..pos + len].copy_from_slice(label.as_bytes());
        pos += len;
    }
    buf[pos] = 0;
    pos += 1;
    buf[pos..pos + 2].copy_from_slice(&1u16.to_be_bytes()); // QTYPE = A
    buf[pos + 2..pos + 4].copy_from_slice(&1u16.to_be_bytes()); // QCLASS = IN
    Some(pos + 4)
}

fn skip_dns_name(pkt: &[u8], mut off: usize) -> Option<usize> {
    for _ in 0..128 {
        let len = *pkt.get(off)?;
        if len == 0 {
            return Some(off + 1);
        }
        if (len & 0xC0) == 0xC0 {
            let _ = pkt.get(off + 1)?;
            return Some(off + 2);
        }
        off = off.checked_add(1 + len as usize)?;
        if off > pkt.len() {
            return None;
        }
    }
    None
}

fn parse_dns_a_response(pkt: &[u8], tx_id: u16) -> Option<Ipv4Addr> {
    if pkt.len() < 12 {
        return None;
    }
    if pkt[0..2] != tx_id.to_be_bytes() {
        return None;
    }
    if (pkt[2] & 0x80) == 0 || (pkt[3] & 0x0F) != 0 {
        return None;
    }
    let qdcount = u16::from_be_bytes([pkt[4], pkt[5]]);
    let ancount = u16::from_be_bytes([pkt[6], pkt[7]]);
    if ancount == 0 {
        return None;
    }

    let mut off = 12usize;
    for _ in 0..qdcount {
        off = skip_dns_name(pkt, off)?;
        off = off.checked_add(4)?;
        if off > pkt.len() {
            return None;
        }
    }

    for _ in 0..ancount {
        off = skip_dns_name(pkt, off)?;
        if off + 10 > pkt.len() {
            return None;
        }
        let rtype = u16::from_be_bytes([pkt[off], pkt[off + 1]]);
        let rclass = u16::from_be_bytes([pkt[off + 2], pkt[off + 3]]);
        let rdlen = u16::from_be_bytes([pkt[off + 8], pkt[off + 9]]) as usize;
        off += 10;
        if off + rdlen > pkt.len() {
            return None;
        }
        if rtype == 1 && rclass == 1 && rdlen == 4 {
            return Some(Ipv4Addr::new(
                pkt[off],
                pkt[off + 1],
                pkt[off + 2],
                pkt[off + 3],
            ));
        }
        off += rdlen;
    }
    None
}

/// Sends a single DNS A-record query concurrently to all `servers` over one non-blocking UDP socket,
/// returning the first valid IPv4 answer before `deadline`.
pub fn dns_query_a_servers(
    host: &str,
    servers: &[Ipv4Addr],
    deadline: Instant,
) -> Option<Ipv4Addr> {
    if servers.is_empty() || Instant::now() >= deadline {
        return None;
    }
    let tx_id = (unsafe { libc::getpid() } as u16) ^ 0xA55A;
    let mut qbuf = [0u8; 512];
    let qlen = build_dns_a_query(host, tx_id, &mut qbuf)?;

    let sock = Fd(unsafe {
        libc::socket(
            libc::AF_INET,
            libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    });
    if sock.0 < 0 {
        return None;
    }

    let mut sent_any = false;
    for &srv in servers {
        let sa = make_sockaddr_in(srv, 53);
        let n = unsafe {
            libc::sendto(
                sock.0,
                qbuf.as_ptr() as *const libc::c_void,
                qlen,
                0,
                &sa as *const libc::sockaddr_in as *const libc::sockaddr,
                std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
            )
        };
        if n > 0 {
            sent_any = true;
        }
    }
    if !sent_any {
        return None;
    }

    let mut rbuf = [0u8; 512];
    loop {
        let rem = remaining_ms(deadline);
        if rem <= 0 {
            return None;
        }
        let mut pfd = libc::pollfd {
            fd: sock.0,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, rem) };
        if rc < 0 {
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return None;
        }
        if rc == 0 {
            return None;
        }
        if (pfd.revents & libc::POLLIN) != 0 {
            let n = unsafe {
                libc::recvfrom(
                    sock.0,
                    rbuf.as_mut_ptr() as *mut libc::c_void,
                    rbuf.len(),
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if n > 0
                && let Some(ip) = parse_dns_a_response(&rbuf[..n as usize], tx_id)
            {
                return Some(ip);
            }
        }
        if Instant::now() >= deadline {
            return None;
        }
    }
}

/// Resolves an IPv4 address using /etc/resolv.conf nameservers raced simultaneously.
pub fn resolve_ipv4_deadline(host: &str, deadline: Instant) -> Option<Ipv4Addr> {
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        return Some(ip);
    }
    let mut servers = Vec::with_capacity(4);
    if let Some(content) = crate::utils::read_to_string("/etc/resolv.conf") {
        for line in content.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("nameserver")
                && let Some(tok) = rest.split_whitespace().next()
                && let Ok(ip) = tok.parse::<Ipv4Addr>()
                && !servers.contains(&ip)
            {
                servers.push(ip);
            }
        }
    }
    if servers.is_empty() {
        servers.push(Ipv4Addr::new(1, 1, 1, 1));
        servers.push(Ipv4Addr::new(8, 8, 8, 8));
    }
    dns_query_a_servers(host, &servers, deadline)
}

/// Non-blocking TCP connect + HTTP/1.0 GET strictly bounded by `deadline`.
pub fn http_get_ipv4(
    ip: Ipv4Addr,
    port: u16,
    host_header: &str,
    path: &str,
    deadline: Instant,
) -> Option<String> {
    if Instant::now() >= deadline {
        return None;
    }

    let sock = Fd(unsafe {
        libc::socket(
            libc::AF_INET,
            libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    });
    if sock.0 < 0 {
        return None;
    }

    let one: libc::c_int = 1;
    unsafe {
        libc::setsockopt(
            sock.0,
            libc::IPPROTO_TCP,
            libc::TCP_NODELAY,
            &one as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }

    let sa = make_sockaddr_in(ip, port);
    let conn_rc = unsafe {
        libc::connect(
            sock.0,
            &sa as *const libc::sockaddr_in as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        )
    };
    if conn_rc < 0 {
        let err = std::io::Error::last_os_error().raw_os_error();
        if err != Some(libc::EINPROGRESS) {
            return None;
        }
        loop {
            let rem = remaining_ms(deadline);
            if rem <= 0 {
                return None;
            }
            let mut pfd = libc::pollfd {
                fd: sock.0,
                events: libc::POLLOUT,
                revents: 0,
            };
            let rc = unsafe { libc::poll(&mut pfd, 1, rem) };
            if rc < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return None;
            }
            if rc == 0 {
                return None;
            }
            let mut so_err: libc::c_int = 0;
            let mut slen = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
            let gsrc = unsafe {
                libc::getsockopt(
                    sock.0,
                    libc::SOL_SOCKET,
                    libc::SO_ERROR,
                    &mut so_err as *mut _ as *mut libc::c_void,
                    &mut slen,
                )
            };
            if gsrc < 0 || so_err != 0 {
                return None;
            }
            break;
        }
    }

    let req = format!(
        "GET {} HTTP/1.0\r\nHost: {}\r\nUser-Agent: curl/8.0\r\nConnection: close\r\n\r\n",
        path, host_header
    );
    let req_bytes = req.as_bytes();
    let mut sent = 0usize;
    while sent < req_bytes.len() {
        let rem = remaining_ms(deadline);
        if rem <= 0 {
            return None;
        }
        let mut pfd = libc::pollfd {
            fd: sock.0,
            events: libc::POLLOUT,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, rem) };
        if rc <= 0 {
            if rc < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return None;
        }
        let n = unsafe {
            libc::send(
                sock.0,
                req_bytes[sent..].as_ptr() as *const libc::c_void,
                req_bytes.len() - sent,
                libc::MSG_NOSIGNAL,
            )
        };
        if n > 0 {
            sent += n as usize;
        } else if n < 0 {
            let e = std::io::Error::last_os_error().raw_os_error();
            if e == Some(libc::EAGAIN) || e == Some(libc::EWOULDBLOCK) || e == Some(libc::EINTR) {
                continue;
            }
            return None;
        } else {
            return None;
        }
    }

    let mut resp_buf = [0u8; 4096];
    let mut total = 0usize;
    while total < resp_buf.len() {
        let rem = remaining_ms(deadline);
        if rem <= 0 {
            break;
        }
        let mut pfd = libc::pollfd {
            fd: sock.0,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, rem) };
        if rc < 0 {
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            break;
        }
        if rc == 0 {
            break;
        }
        let n = unsafe {
            libc::recv(
                sock.0,
                resp_buf[total..].as_mut_ptr() as *mut libc::c_void,
                resp_buf.len() - total,
                0,
            )
        };
        if n > 0 {
            total += n as usize;
        } else if n == 0 {
            break; // EOF
        } else {
            let e = std::io::Error::last_os_error().raw_os_error();
            if e == Some(libc::EAGAIN) || e == Some(libc::EWOULDBLOCK) || e == Some(libc::EINTR) {
                continue;
            }
            break;
        }
    }

    let resp = std::str::from_utf8(&resp_buf[..total]).ok()?;
    let (headers, body) = resp.split_once("\r\n\r\n")?;
    let status_line = headers.lines().next()?;
    if !status_line.contains(" 200") {
        return None;
    }
    let trimmed = body.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}
