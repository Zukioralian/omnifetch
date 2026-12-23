use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut result = None;
    let mut line = [0u8; 256];
    crate::utils::scan_dir_while(c"/sys/class/video4linux", |name, dirfd| {
        if let Some(n) = crate::utils::read_line_at(dirfd, name, b"/index", &mut line)
            && &line[..n] != b"0"
        {
            return true;
        }
        if let Some(n) = crate::utils::read_line_at(dirfd, name, b"/name", &mut line) {
            let raw = String::from_utf8_lossy(&line[..n]).into_owned();
            let clean = raw.split_once(':').map(|(c, _)| c).unwrap_or(&raw);
            let name = clean.replace('_', " ").trim().to_string();
            if !name.is_empty() {
                let mut vars = HashMap::with_capacity(1);
                vars.insert("camera".into(), name.clone());
                result = Some((name, vars));
                return false;
            }
        }
        true
    });
    result
}
