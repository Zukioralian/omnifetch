use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // getenv bytes; to_lowercase on the trimmed view only when set.
    // Note: the previous env::var value was not trimmed, so compare
    // the untrimmed lowercased value exactly as before.
    let mut server = crate::utils::env_bytes(c"XDG_SESSION_TYPE")
        .and_then(|v| std::str::from_utf8(v).ok())
        .unwrap_or_default()
        .to_lowercase();
    if server == "xorg" {
        server = "x11".to_string();
    }

    if server.is_empty() || server == "tty" {
        if crate::utils::env_present(c"WAYLAND_DISPLAY")
            || crate::utils::env_present(c"WAYLAND_SOCKET")
        {
            if crate::utils::exists_bytes(b"/mnt/wslg") {
                server = "wayland (WSLg)".to_string();
            } else {
                server = "wayland".to_string();
            }
        } else if crate::utils::env_present(c"DISPLAY") {
            server = "x11".to_string();
        } else if server.is_empty() && crate::utils::env_bytes(c"TERM") == Some(b"linux".as_slice())
        {
            server = "tty".to_string();
        }
    }

    if server.is_empty() {
        return None;
    }
    let mut vars = HashMap::with_capacity(2);
    vars.insert("server".to_string(), server.clone());
    vars.insert("s".to_string(), server.clone());
    Some((server, vars))
}
