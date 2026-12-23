use std::collections::HashMap;

fn vendor_from_str(s: &[u8]) -> Option<&'static str> {
    use crate::utils::contains_ignore_ascii_case as contains;
    if contains(s, b"nvidia") {
        Some("NVIDIA")
    } else if contains(s, b"mesa") {
        Some("Mesa")
    } else if contains(s, b"amd") || contains(s, b"radeon") {
        Some("AMD")
    } else {
        None
    }
}

fn process_manifest(dirfd: i32, name: &[u8], file_name: &[u8], vendors: &mut Vec<String>) {
    let mut buf = [0u8; 8192];
    let Some(content) = crate::utils::read_file_at_cow(dirfd, name, b"", &mut buf) else {
        return;
    };
    if std::str::from_utf8(&content).is_err() {
        return;
    }
    let Some(lib_path) = crate::utils::json_str_value(&content, b"\"library_path\"") else {
        return;
    };
    if lib_path.is_empty() {
        return;
    }
    if lib_path.contains(&b'/') && !crate::utils::exists_bytes(lib_path) {
        return;
    }
    if let Some(v) = vendor_from_str(lib_path).or_else(|| vendor_from_str(file_name))
        && !vendors.iter().any(|x| x == v)
    {
        vendors.push(v.to_string());
    }
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut vendors: Vec<String> = Vec::new();

    if let Some(files) = crate::utils::env_bytes(c"__EGL_VENDOR_LIBRARY_FILENAMES")
        && std::str::from_utf8(files).is_ok()
    {
        for f in files.split(|&b| b == b':').filter(|s| !s.is_empty()) {
            let file_name = f
                .rsplit(|&b| b == b'/')
                .find(|s| !s.is_empty())
                .unwrap_or(f);
            process_manifest(libc::AT_FDCWD, f, file_name, &mut vendors);
        }
    }

    let mut dirs: Vec<Vec<u8>> = vec![
        b"/usr/share/glvnd/egl_vendor.d".to_vec(),
        b"/usr/local/share/glvnd/egl_vendor.d".to_vec(),
    ];
    for d in crate::utils::xdg_data_dirs() {
        let mut p = d.clone();
        if !p.ends_with(b"/") {
            p.push(b'/');
        }
        p.extend_from_slice(b"glvnd/egl_vendor.d");
        if !dirs.contains(&p) {
            dirs.push(p);
        }
    }

    for dir in &dirs {
        crate::utils::scan_dir_bytes_while(dir, |name, dirfd| {
            if crate::utils::has_extension(name, b"json") {
                process_manifest(dirfd, name, name, &mut vendors);
            }
            true
        });
    }

    if vendors.is_empty() {
        return None;
    }
    vendors.sort();
    let display = vendors.join(", ");
    let mut vars = HashMap::with_capacity(2);
    vars.insert("drivers".into(), display.clone());
    vars.insert("count".into(), vendors.len().to_string());
    Some((display, vars))
}
