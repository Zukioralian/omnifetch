use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut buf = [0u8; 4096];
    let content =
        crate::utils::read_file_at_cow(libc::AT_FDCWD, b"/proc/net/wireless", b"", &mut buf)?;
    let content = std::str::from_utf8(&content).ok()?;
    for line in content.lines() {
        if line.contains(':') && !line.starts_with("Inter") && !line.starts_with(" face") {
            let (iface, rest) = line.split_once(':')?;
            let mut it = rest.split_ascii_whitespace();
            it.next(); // status
            let quality = it.next()?.trim_end_matches('.');
            let signal = it.next()?.trim_end_matches('.');
            let display = format!(
                "{} (Quality: {}, Signal: {} dBm)",
                iface.trim(),
                quality,
                signal
            );
            let mut vars = HashMap::with_capacity(4);
            vars.insert("interface".into(), iface.trim().to_string());
            vars.insert("quality".into(), quality.to_string());
            vars.insert("signal".into(), signal.to_string());
            vars.insert("dbm".into(), signal.to_string());
            return Some((display, vars));
        }
    }
    None
}
