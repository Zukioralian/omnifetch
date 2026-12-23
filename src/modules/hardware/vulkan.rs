use std::collections::HashMap;

fn vendor_from_name(name: &[u8]) -> Option<&'static str> {
    use crate::utils::contains_ignore_ascii_case as contains;
    if contains(name, b"nvidia") {
        Some("NVIDIA")
    } else if contains(name, b"intel") {
        Some("Intel")
    } else if contains(name, b"radeon") || contains(name, b"amd") || contains(name, b"amdgpu") {
        Some("AMD")
    } else if contains(name, b"lvp")
        || contains(name, b"lavapipe")
        || contains(name, b"swiftshader")
    {
        Some("Lavapipe (Software)")
    } else if contains(name, b"mesa") {
        Some("Mesa")
    } else if contains(name, b"virtio") {
        Some("Virtio")
    } else {
        None
    }
}

fn process_icd(
    dirfd: i32,
    name: &[u8],
    file_name: &[u8],
    entries_out: &mut Vec<String>,
    max_api: &mut Option<String>,
) {
    let mut buf = [0u8; 8192];
    let Some(content) = crate::utils::read_file_at_cow(dirfd, name, b"", &mut buf) else {
        return;
    };
    // Previous reader was read_to_string: invalid UTF-8 skips the file.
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
    if let Some(ver) = crate::utils::json_str_value(&content, b"\"api_version\"") {
        let ver = String::from_utf8_lossy(ver).into_owned();
        if max_api.as_deref().map(|m| ver.as_str() > m).unwrap_or(true) {
            *max_api = Some(ver);
        }
    }
    if let Some(v) = vendor_from_name(lib_path).or_else(|| vendor_from_name(file_name))
        && !entries_out.iter().any(|x| x == v)
    {
        entries_out.push(v.to_string());
    }
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut vendors: Vec<String> = Vec::new();
    let mut max_api: Option<String> = None;

    for var in [c"VK_ICD_FILENAMES", c"VK_DRIVER_FILES"] {
        if let Some(files) = crate::utils::env_bytes(var) {
            // env::var semantics: invalid UTF-8 skips the variable.
            if std::str::from_utf8(files).is_err() {
                continue;
            }
            for f in files.split(|&b| b == b':').filter(|s| !s.is_empty()) {
                let file_name = f
                    .rsplit(|&b| b == b'/')
                    .find(|s| !s.is_empty())
                    .unwrap_or(f);
                process_icd(libc::AT_FDCWD, f, file_name, &mut vendors, &mut max_api);
            }
        }
    }

    let mut dirs: Vec<Vec<u8>> = vec![
        b"/etc/vulkan/icd.d".to_vec(),
        b"/usr/share/vulkan/icd.d".to_vec(),
        b"/usr/local/share/vulkan/icd.d".to_vec(),
    ];
    for d in crate::utils::xdg_data_dirs() {
        let mut p = d.clone();
        if !p.ends_with(b"/") {
            p.push(b'/');
        }
        p.extend_from_slice(b"vulkan/icd.d");
        if !dirs.contains(&p) {
            dirs.push(p);
        }
    }

    for dir in &dirs {
        crate::utils::scan_dir_bytes_while(dir, |name, dirfd| {
            if crate::utils::has_extension(name, b"json") {
                process_icd(dirfd, name, name, &mut vendors, &mut max_api);
            }
            true
        });
    }

    if vendors.is_empty() {
        return None;
    }
    let mut display = vendors.join(", ");
    if let Some(ref api) = max_api {
        display = format!("{} (Vulkan {})", display, api);
    }
    let mut vars = HashMap::with_capacity(3);
    vars.insert("drivers".into(), vendors.join(", "));
    vars.insert("count".into(), vendors.len().to_string());
    if let Some(api) = max_api {
        vars.insert("api_version".into(), api);
    }
    Some((display, vars))
}
