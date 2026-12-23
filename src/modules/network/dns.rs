use std::collections::HashMap;

fn parse_resolv(path: &str, servers: &mut Vec<String>) {
    // Stack buffer first, heap fallback only for oversized files;
    // invalid UTF-8 skips the file, as read_to_string did.
    let mut buf = [0u8; 8192];
    let Some(content) =
        crate::utils::read_file_at_cow(libc::AT_FDCWD, path.as_bytes(), b"", &mut buf)
    else {
        return;
    };
    let Ok(content) = std::str::from_utf8(&content) else {
        return;
    };
    for line in content.lines() {
        let line = line.split(['#', ';']).next().unwrap_or("").trim();
        let mut parts = line.split_whitespace();
        if parts.next() == Some("nameserver")
            && let Some(ns) = parts.next()
            && !ns.is_empty()
            && !servers.iter().any(|s| s == ns)
        {
            servers.push(ns.to_string());
        }
    }
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut servers = Vec::new();
    parse_resolv("/etc/resolv.conf", &mut servers);

    if servers.iter().any(|s| s == "127.0.0.53") {
        parse_resolv("/run/systemd/resolve/resolv.conf", &mut servers);
    }
    if servers.iter().any(|s| s == "127.0.0.1") {
        parse_resolv("/var/run/NetworkManager/resolv.conf", &mut servers);
    }
    if servers.is_empty() {
        for fallback in &[
            "/run/resolvconf/resolv.conf",
            "/var/run/dnsmasq/resolv.conf",
            "/etc/resolv.conf.openresolv",
        ] {
            parse_resolv(fallback, &mut servers);
            if !servers.is_empty() {
                break;
            }
        }
    }

    if servers.is_empty() {
        None
    } else {
        let display = servers.join(", ");
        let mut vars = HashMap::with_capacity(1);
        vars.insert("dns".into(), display.clone());
        Some((display, vars))
    }
}
