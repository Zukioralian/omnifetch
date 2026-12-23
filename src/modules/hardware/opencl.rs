use std::collections::HashMap;

fn process_icd(dirfd: i32, name: &[u8], file_name: &[u8], vendors: &mut Vec<String>) {
    let mut buf = [0u8; 4096];
    let Some(content) = crate::utils::read_file_at_cow(dirfd, name, b"", &mut buf) else {
        return;
    };
    // First line, trimmed, UTF-8 validated (read_first_line semantics).
    let end = crate::utils::find_byte(&content, b'\n').unwrap_or(content.len());
    let Ok(lib) = std::str::from_utf8(&content[..end]) else {
        return;
    };
    let lib = lib.trim();
    if lib.is_empty() {
        return;
    }
    if lib.contains('/') && !crate::utils::exists_bytes(lib.as_bytes()) {
        return;
    }
    // Path::file_stem equivalent on the bare file name.
    let stem_bytes = match file_name.iter().rposition(|&b| b == b'.') {
        Some(dot) if dot > 0 => &file_name[..dot],
        _ => file_name,
    };
    let stem = String::from_utf8_lossy(stem_bytes).into_owned();
    use crate::utils::contains_ignore_ascii_case as contains;
    let vendor = if contains(stem_bytes, b"nvidia") {
        "NVIDIA".to_string()
    } else if contains(stem_bytes, b"intel") {
        "Intel".to_string()
    } else if contains(stem_bytes, b"amd")
        || contains(stem_bytes, b"mesa")
        || contains(stem_bytes, b"rusticl")
    {
        "AMD/Mesa".to_string()
    } else if contains(stem_bytes, b"pocl") {
        "POCL".to_string()
    } else if !stem.is_empty() {
        stem
    } else {
        return;
    };
    if !vendors.iter().any(|v| v == &vendor) {
        vendors.push(vendor);
    }
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut vendors: Vec<String> = Vec::new();
    let mut dirs: Vec<Vec<u8>> = vec![
        b"/etc/OpenCL/vendors".to_vec(),
        b"/usr/share/OpenCL/vendors".to_vec(),
    ];

    if let Some(ocl_env) = crate::utils::env_bytes(c"OCL_ICD_VENDORS") {
        // env::var semantics: invalid UTF-8 skips the variable.
        if std::str::from_utf8(ocl_env).is_ok() {
            if crate::utils::is_file_bytes(ocl_env) {
                let file_name = ocl_env
                    .rsplit(|&b| b == b'/')
                    .find(|s| !s.is_empty())
                    .unwrap_or(ocl_env);
                process_icd(libc::AT_FDCWD, ocl_env, file_name, &mut vendors);
            } else if crate::utils::is_dir_bytes(ocl_env) && !dirs.iter().any(|d| d == ocl_env) {
                dirs.insert(0, ocl_env.to_vec());
            }
        }
    }

    for dir in &dirs {
        crate::utils::scan_dir_bytes_while(dir, |name, dirfd| {
            if crate::utils::has_extension(name, b"icd") {
                process_icd(dirfd, name, name, &mut vendors);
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
