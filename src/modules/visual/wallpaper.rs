use std::collections::HashMap;
use std::os::unix::ffi::OsStrExt;

fn first_existing(candidates: &[Vec<u8>]) -> Option<(String, String)> {
    // (path, file content)
    for p in candidates {
        let mut buf = [0u8; 8192];
        if let Some(bytes) = crate::utils::read_file_at_cow(libc::AT_FDCWD, p, b"", &mut buf) {
            if let Ok(c) = std::str::from_utf8(&bytes) {
                return Some((String::from_utf8_lossy(p).into_owned(), c.to_owned()));
            }
        } else if std::fs::read(std::ffi::OsStr::from_bytes(p)).is_ok_and(|b| b.is_empty()) {
            // An existing empty first candidate wins (and then yields
            // no wallpaper), as with the old read_to_string path;
            // read_file_at_cow reports empty files as None.
            return Some((String::from_utf8_lossy(p).into_owned(), String::new()));
        }
    }
    None
}

fn join_home(home: &[u8], rel: &[u8]) -> Vec<u8> {
    if home.is_empty() {
        return rel.to_vec();
    }
    let mut path = home.to_vec();
    if !path.ends_with(b"/") {
        path.push(b'/');
    }
    path.extend_from_slice(rel);
    path
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let home = crate::utils::env_bytes(c"HOME")?;
    let candidates = [
        join_home(home, b".config/hypr/hyprpaper.conf"),
        join_home(home, b".config/sway/config"),
        join_home(home, b".config/nitrogen/bg-saved.cfg"),
    ];
    let (source, content) = first_existing(&candidates)?;

    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("wallpaper") {
            let rhs = rest.trim().trim_start_matches('=').trim();
            let path = rhs
                .split_once(',')
                .map(|(_, p)| p)
                .unwrap_or(rhs)
                .trim()
                .trim_matches('"')
                .trim_start_matches("file://")
                .to_string();
            if !path.is_empty() {
                return Some(build(path, &source));
            }
        }
        if line.starts_with("output ")
            && let Some((_, after_bg)) = line.split_once(" bg ")
            && let Some(path) = after_bg.split_whitespace().next()
        {
            let path = path
                .trim_matches('"')
                .trim_start_matches("file://")
                .to_string();
            if !path.is_empty() {
                return Some(build(path, &source));
            }
        }
        if let Some(rest) = line.strip_prefix("bg ")
            && let Some(path) = rest.split_whitespace().nth(1)
        {
            let path = path
                .trim_matches('"')
                .trim_start_matches("file://")
                .to_string();
            if !path.is_empty() {
                return Some(build(path, &source));
            }
        }
        if let Some(rest) = line.strip_prefix("file=") {
            let path = rest.trim().trim_start_matches("file://").to_string();
            if !path.is_empty() {
                return Some(build(path, &source));
            }
        }
    }
    None
}

fn build(path: String, source: &str) -> (String, HashMap<String, String>) {
    let mut vars = HashMap::with_capacity(3);
    vars.insert("wallpaper".into(), path.clone());
    vars.insert("path".into(), path.clone());
    vars.insert("source".into(), source.to_string());
    (path, vars)
}
