use super::raw_net::{http_get_ipv4, resolve_ipv4_deadline};
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

/// Default deadline for the plain `collect()` contract; the SWR
/// paths in main pass an explicit deadline instead.
#[allow(dead_code)]
const DEFAULT_TIMEOUT_MS: u64 = 150;

/// Percent-encode one URL component (path segment or query value).
/// Only RFC 3986 unreserved bytes pass through, so a location or
/// format containing `&`, `#`, `?`, `/`, spaces or non-ASCII can
/// never break out of its component and inject extra query
/// parameters; the server decodes `%XX` back to the raw text
/// (wttr.in format codes like `%l` therefore travel as `%25l`).
fn push_encoded(out: &mut String, text: &str) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                out.push('%');
                out.push(HEX[(byte >> 4) as usize] as char);
                out.push(HEX[(byte & 0x0f) as usize] as char);
            }
        }
    }
}

/// Request path for the configured location/format/unit. The
/// defaults (no location, format `1`, metric) reproduce the
/// historical `/?format=1` byte-for-byte; imperial appends `&u`
/// (Fahrenheit/mph), as fastfetch does. An empty format falls back
/// to `1` rather than asking wttr.in for its full HTML page.
fn build_path(location: &str, format: &str, imperial: bool) -> String {
    let location = location.trim();
    let format = format.trim();
    let format = if format.is_empty() { "1" } else { format };
    let mut path = String::with_capacity(location.len() + format.len() + 16);
    path.push('/');
    if !location.is_empty() {
        push_encoded(&mut path, location);
    }
    path.push_str("?format=");
    push_encoded(&mut path, format);
    if imperial {
        path.push_str("&u");
    }
    path
}

pub fn collect_with_deadline(
    weather_ip: &str,
    weather_host: &str,
    location: &str,
    format: &str,
    imperial: bool,
    deadline: Instant,
) -> Option<(String, HashMap<String, String>)> {
    collect_at(
        weather_ip,
        80,
        weather_host,
        location,
        format,
        imperial,
        deadline,
    )
}

/// `collect_with_deadline` with an explicit port, so tests can point
/// it at a local fake server; production always uses port 80.
fn collect_at(
    weather_ip: &str,
    port: u16,
    weather_host: &str,
    location: &str,
    format: &str,
    imperial: bool,
    deadline: Instant,
) -> Option<(String, HashMap<String, String>)> {
    let ip = if !weather_ip.trim().is_empty() {
        weather_ip.trim().parse::<Ipv4Addr>().ok()
    } else {
        None
    }
    .or_else(|| resolve_ipv4_deadline(weather_host, deadline))?;

    let path = build_path(location, format, imperial);
    let weather = http_get_ipv4(ip, port, weather_host, &path, deadline)?;
    let mut vars = HashMap::with_capacity(1);
    vars.insert("weather".into(), weather.clone());
    Some((weather, vars))
}

#[allow(dead_code)]
pub fn collect() -> Option<(String, HashMap<String, String>)> {
    collect_with_deadline(
        "5.9.243.187",
        "wttr.in",
        "",
        "1",
        false,
        Instant::now() + Duration::from_millis(DEFAULT_TIMEOUT_MS),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn default_path_is_byte_identical_to_historical() {
        assert_eq!(build_path("", "1", false), "/?format=1");
        // Whitespace-only location/format behave as the defaults.
        assert_eq!(build_path("  ", "", false), "/?format=1");
    }

    #[test]
    fn location_format_and_unit_shape_the_path() {
        assert_eq!(build_path("Kyiv", "1", false), "/Kyiv?format=1");
        assert_eq!(build_path("Kyiv", "3", true), "/Kyiv?format=3&u");
        assert_eq!(build_path("", "1", true), "/?format=1&u");
        // wttr.in format codes are raw text here; `%` is encoded for
        // transport and decoded back by the server.
        assert_eq!(
            build_path("Kyiv", "%l: %c %t", false),
            "/Kyiv?format=%25l%3A%20%25c%20%25t"
        );
    }

    #[test]
    fn encoding_blocks_query_injection_and_keeps_unicode() {
        // `&`, `#`, `?`, `/` in either component stay data, never
        // structure: no smuggled `&u`, fragment, or extra path.
        assert_eq!(
            build_path("A&B#C?D/E", "1&u#x", false),
            "/A%26B%23C%3FD%2FE?format=1%26u%23x"
        );
        assert_eq!(build_path("New York", "1", false), "/New%20York?format=1");
        // Київ in UTF-8 percent-encoding.
        assert_eq!(
            build_path("Київ", "1", false),
            "/%D0%9A%D0%B8%D1%97%D0%B2?format=1"
        );
        // Unreserved punctuation (wttr.in `~landmark`, dotted names)
        // passes through untouched.
        assert_eq!(
            build_path("~Eiffel-Tower_1.2", "1", false),
            "/~Eiffel-Tower_1.2?format=1"
        );
    }

    #[test]
    fn collect_sends_encoded_path_to_fake_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            loop {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
                if request.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            stream
                .write_all(b"HTTP/1.0 200 OK\r\n\r\nSunny +20C\n")
                .unwrap();
            String::from_utf8(request).unwrap()
        });
        let (value, vars) = collect_at(
            "127.0.0.1",
            port,
            "wttr.in",
            "New York&u",
            "%l %t",
            true,
            Instant::now() + Duration::from_secs(5),
        )
        .expect("fake server answers");
        assert_eq!(value, "Sunny +20C");
        assert_eq!(vars["weather"], "Sunny +20C");
        let request = server.join().unwrap();
        let request_line = request.lines().next().unwrap();
        assert_eq!(
            request_line,
            "GET /New%20York%26u?format=%25l%20%25t&u HTTP/1.0"
        );
    }
}
