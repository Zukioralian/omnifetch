use std::collections::HashMap;
use std::ffi::CStr;
use std::net::{Ipv4Addr, Ipv6Addr};

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 || ifap.is_null() {
            return None;
        }

        let mut ipv4_result: Option<(String, String)> = None;
        let mut ipv6_result: Option<(String, String)> = None;

        let mut cur = ifap;
        while !cur.is_null() {
            let ifa = &*cur;
            let flags = ifa.ifa_flags as i32;
            let is_running = (flags & libc::IFF_RUNNING) != 0;
            let is_loopback = (flags & libc::IFF_LOOPBACK) != 0;

            if is_running && !is_loopback && !ifa.ifa_addr.is_null() && !ifa.ifa_name.is_null() {
                let family = (*ifa.ifa_addr).sa_family as i32;
                let ifname = CStr::from_ptr(ifa.ifa_name).to_string_lossy();

                if family == libc::AF_INET && ipv4_result.is_none() {
                    let addr_in = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                    let ip = Ipv4Addr::from(addr_in.sin_addr.s_addr.to_ne_bytes()).to_string();
                    ipv4_result = Some((ip, ifname.into_owned()));
                } else if family == libc::AF_INET6 && ipv6_result.is_none() {
                    let addr_in6 = &*(ifa.ifa_addr as *const libc::sockaddr_in6);
                    let s6 = addr_in6.sin6_addr.s6_addr;
                    // Skip link-local fe80::/10
                    if !(s6[0] == 0xfe && (s6[1] & 0xc0) == 0x80) {
                        let ip = Ipv6Addr::from(s6).to_string();
                        ipv6_result = Some((ip, ifname.into_owned()));
                    }
                }
            }
            if ipv4_result.is_some() && ipv6_result.is_some() {
                break;
            }
            cur = ifa.ifa_next;
        }

        libc::freeifaddrs(ifap);

        if let Some((ip, ifname)) = ipv4_result.or(ipv6_result) {
            let ip_str = format!("{} ({})", ip, ifname);
            let mut vars = HashMap::with_capacity(2);
            vars.insert("ip".into(), ip_str.clone());
            vars.insert("ifname".into(), ifname);
            return Some((ip_str, vars));
        }
    }
    None
}
