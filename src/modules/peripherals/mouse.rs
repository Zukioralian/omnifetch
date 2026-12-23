use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // The parsed input/devices snapshot is only touched when sysfs
    // found no mouse, preserving the previous lazy proc read.
    collect_with_proc(crate::utils::input_devices)
}

pub fn collect_with_proc(
    read_proc: impl FnOnce() -> Option<&'static [crate::utils::InputDevice]>,
) -> Option<(String, HashMap<String, String>)> {
    let mut mice = Vec::new();
    let mut serials = Vec::new();

    // Shared /sys/class/input scan with gamepad; mouse* entries in
    // sorted order, name/uniq read relative to the snapshot dirfd.
    let dirfd = crate::utils::input_class_dirfd();
    let mut names: Vec<&String> = crate::utils::input_class_names()
        .iter()
        .filter(|name| name.starts_with("mouse"))
        .collect();
    names.sort();
    let mut buf = [0u8; 1024];
    for entry_name in names {
        if let Some(n) =
            crate::utils::read_file_at(dirfd, entry_name.as_bytes(), b"/device/name", &mut buf)
        {
            let Ok(raw_name) = std::str::from_utf8(&buf[..n]) else {
                continue;
            };
            let name = raw_name.trim().to_string();
            let lower = name.to_lowercase();
            if !name.is_empty() && !lower.contains("touchpad") && !mice.iter().any(|m| m == &name) {
                mice.push(name);
                if let Some(n) = crate::utils::read_file_at(
                    dirfd,
                    entry_name.as_bytes(),
                    b"/device/uniq",
                    &mut buf,
                ) && let Ok(raw_uniq) = std::str::from_utf8(&buf[..n])
                {
                    let u = raw_uniq.trim();
                    if !u.is_empty() {
                        serials.push(u.to_string());
                    }
                }
            }
        }
    }

    if mice.is_empty()
        && let Some(devices) = read_proc()
    {
        add_proc_mice(devices, &mut mice, &mut serials);
    }

    finish(mice, serials)
}

// Kept as a testable entry point over explicit content.
#[allow(dead_code)]
pub fn collect_from_content(content: &str) -> Option<(String, HashMap<String, String>)> {
    let mut mice = Vec::new();
    let mut serials = Vec::new();
    add_proc_mice(
        &crate::utils::parse_input_devices(content),
        &mut mice,
        &mut serials,
    );
    finish(mice, serials)
}

fn add_proc_mice(
    devices: &[crate::utils::InputDevice],
    mice: &mut Vec<String>,
    serials: &mut Vec<String>,
) {
    for device in devices {
        if device.has_handlers
            && device.block_contains_mouse
            && let Some(line) = device.name_lines.last()
        {
            let name = line
                .strip_prefix("N: Name=")
                .unwrap_or(line)
                .trim()
                .trim_matches('"');
            if !name.is_empty()
                && !name.to_lowercase().contains("touchpad")
                && !mice.iter().any(|mouse| mouse == name)
            {
                mice.push(name.to_string());
                if let Some(uniq) = &device.uniq {
                    serials.push(uniq.clone());
                }
            }
        }
    }
}

fn finish(mice: Vec<String>, serials: Vec<String>) -> Option<(String, HashMap<String, String>)> {
    if mice.is_empty() {
        None
    } else {
        let display = mice.join(", ");
        let mut vars = HashMap::with_capacity(2);
        vars.insert("mouse".into(), display.clone());
        if !serials.is_empty() {
            vars.insert("serial".into(), serials.join(", "));
        }
        Some((display, vars))
    }
}
