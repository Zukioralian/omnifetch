use std::collections::HashMap;
fn non_empty_env(key: &std::ffi::CStr) -> String {
    crate::utils::env_trimmed_str(key)
        .map(str::to_string)
        .unwrap_or_default()
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut name = non_empty_env(c"XCURSOR_THEME");
    let mut size = non_empty_env(c"XCURSOR_SIZE");

    if name.is_empty() {
        name = non_empty_env(c"HYPRCURSOR_THEME");
    }
    if size.is_empty() {
        size = non_empty_env(c"HYPRCURSOR_SIZE");
    }

    // Qt/KDE cursor (kdeglobals [Mouse] cursorTheme/cursorSize)
    // when the environment does not name one; the snapshot is only
    // built when a field is actually missing.
    if name.is_empty() || size.is_empty() {
        let qt = crate::utils::qt_settings();
        if name.is_empty()
            && let Some(cursor) = qt.cursor()
        {
            name = cursor.to_string();
        }
        if size.is_empty()
            && let Some(cursor_size) = qt.cursor_size()
        {
            size = cursor_size.to_string();
        }
    }

    if name.is_empty()
        && let Some(home) = crate::utils::env_bytes(c"HOME").filter(|s| !s.is_empty())
    {
        let mut home_path = home.to_vec();
        if !home_path.ends_with(b"/") {
            home_path.push(b'/');
        }
        home_path.extend_from_slice(b".icons/default/index.theme");
        for path in [home_path, b"/usr/share/icons/default/index.theme".to_vec()] {
            let mut buf = [0u8; 4096];
            let content = crate::utils::read_file_at_cow(libc::AT_FDCWD, &path, b"", &mut buf)
                .and_then(|bytes| std::str::from_utf8(&bytes).ok().map(str::to_owned));
            if let Some(content) = content {
                for line in content.lines() {
                    if let Some((k, v)) = line.split_once('=')
                        && k.trim() == "Inherits"
                    {
                        let val = v.trim().trim_matches(['"', '\'']);
                        if !val.is_empty() {
                            name = val.to_string();
                            break;
                        }
                    }
                }
            }
            if !name.is_empty() {
                break;
            }
        }
    }

    if name.is_empty() && size.is_empty() {
        return None;
    }

    let display = if !name.is_empty() && !size.is_empty() {
        format!("{} ({})", name, size)
    } else if !name.is_empty() {
        name.clone()
    } else {
        size.clone()
    };

    let mut vars = HashMap::with_capacity(4);
    vars.insert("name".into(), name.clone());
    vars.insert("n".into(), name);
    vars.insert("size".into(), size.clone());
    vars.insert("s".into(), size);
    Some((display, vars))
}
