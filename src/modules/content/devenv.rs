use std::collections::HashMap;

struct Toolchain {
    binary: &'static str,
    label: &'static str,
    var: &'static str,
}

const TOOLCHAINS: &[Toolchain] = &[
    Toolchain {
        binary: "rustc",
        label: "Rust",
        var: "rust",
    },
    Toolchain {
        binary: "gcc",
        label: "GCC",
        var: "gcc",
    },
    Toolchain {
        binary: "clang",
        label: "Clang",
        var: "clang",
    },
    Toolchain {
        binary: "go",
        label: "Go",
        var: "go",
    },
    Toolchain {
        binary: "python3",
        label: "Python",
        var: "python",
    },
    Toolchain {
        binary: "node",
        label: "Node",
        var: "node",
    },
    Toolchain {
        binary: "java",
        label: "Java",
        var: "java",
    },
    Toolchain {
        binary: "bun",
        label: "Bun",
        var: "bun",
    },
    Toolchain {
        binary: "deno",
        label: "Deno",
        var: "deno",
    },
];

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let path = crate::utils::env_bytes(c"PATH")?;
    let mut found: Vec<Option<String>> = vec![None; TOOLCHAINS.len()];
    // Probe with a stack-built path and a bare stat instead of allocating
    // a PathBuf per (directory, tool) pair. Duplicate PATH directories
    // (common with layered shell profiles) are probed only once; the
    // first occurrence wins, so reported paths are unchanged.
    let mut seen_dirs: Vec<&[u8]> = Vec::new();
    let mut path_buf = [0u8; 512];
    for dir in path.split(|&b| b == b':') {
        // Dedup on the trimmed form actually probed ("/usr/bin/" and
        // "/usr/bin" build the same candidate paths).
        let dir_key = if dir.len() > 1 {
            let mut end = dir.len();
            while end > 1 && dir[end - 1] == b'/' {
                end -= 1;
            }
            &dir[..end]
        } else {
            dir
        };
        if seen_dirs.contains(&dir_key) {
            continue;
        }
        seen_dirs.push(dir_key);
        for (index, tool) in TOOLCHAINS.iter().enumerate() {
            if found[index].is_some() {
                continue;
            }
            let binary = tool.binary.as_bytes();
            let dir_trimmed = if dir.len() > 1 {
                let mut end = dir.len();
                while end > 1 && dir[end - 1] == b'/' {
                    end -= 1;
                }
                &dir[..end]
            } else {
                dir
            };
            let sep = usize::from(!dir_trimmed.is_empty() && dir_trimmed != b"/");
            let total = dir_trimmed.len() + sep + binary.len();
            if total >= path_buf.len() {
                continue;
            }
            path_buf[..dir_trimmed.len()].copy_from_slice(dir_trimmed);
            if sep == 1 {
                path_buf[dir_trimmed.len()] = b'/';
            }
            path_buf[dir_trimmed.len() + sep..total].copy_from_slice(binary);
            path_buf[total] = 0;
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            let rc = unsafe { libc::stat(path_buf.as_ptr() as *const libc::c_char, &mut st) };
            if rc == 0 && st.st_mode & libc::S_IFMT == libc::S_IFREG {
                found[index] = Some(String::from_utf8_lossy(&path_buf[..total]).into_owned());
            }
        }
        if found.iter().all(Option::is_some) {
            break;
        }
    }

    let mut vars = HashMap::with_capacity(TOOLCHAINS.len() + 1);
    let mut names: Vec<&str> = Vec::new();
    for (tool, found) in TOOLCHAINS.iter().zip(found) {
        if let Some(found) = found {
            names.push(tool.label);
            vars.insert(tool.var.to_string(), found);
        }
    }
    if names.is_empty() {
        return None;
    }
    let display = names.join(", ");
    vars.insert("toolchains".to_string(), display.clone());
    Some((display, vars))
}
