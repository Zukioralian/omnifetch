use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut gamepads = Vec::new();
    let mut serials = Vec::new();
    let mut batteries = Vec::new();

    // Shared /sys/class/input scan with mouse; js* entries in sorted
    // order, everything else read relative to dirfds.
    let dirfd = crate::utils::input_class_dirfd();
    let mut js_names: Vec<&String> = crate::utils::input_class_names()
        .iter()
        .filter(|name| name.starts_with("js"))
        .collect();
    js_names.sort();

    let mut line = [0u8; 256];
    for entry_name in js_names {
        let name =
            crate::utils::read_line_at(dirfd, entry_name.as_bytes(), b"/device/name", &mut line)
                .map(|n| String::from_utf8_lossy(&line[..n]).trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Connected Gamepad".to_string());
        gamepads.push(name);

        if let Some(n) =
            crate::utils::read_line_at(dirfd, entry_name.as_bytes(), b"/device/uniq", &mut line)
        {
            let u = String::from_utf8_lossy(&line[..n]);
            let u = u.trim();
            if !u.is_empty() {
                serials.push(u.to_string());
            }
        }

        // <entry>/device/device/power_supply/<ps>/{capacity,capacity_level}
        let mut ps_path = Vec::with_capacity(entry_name.len() + 28);
        ps_path.extend_from_slice(entry_name.as_bytes());
        ps_path.extend_from_slice(b"/device/device/power_supply");
        crate::utils::scan_dir_at_while(dirfd, &ps_path, |ps_name, ps_fd| {
            let mut cap_line = [0u8; 64];
            if let Some(n) = crate::utils::read_line_at(ps_fd, ps_name, b"/capacity", &mut cap_line)
            {
                if n > 0 {
                    batteries.push(format!(
                        "{}%",
                        String::from_utf8_lossy(&cap_line[..n]).trim()
                    ));
                    return false;
                }
            } else if let Some(n) =
                crate::utils::read_line_at(ps_fd, ps_name, b"/capacity_level", &mut cap_line)
            {
                let pct = match String::from_utf8_lossy(&cap_line[..n]).trim() {
                    "Critical" => Some("1%"),
                    "Low" => Some("25%"),
                    "Normal" => Some("50%"),
                    "High" => Some("75%"),
                    "Full" => Some("100%"),
                    _ => None,
                };
                if let Some(p) = pct {
                    batteries.push(p.to_string());
                    return false;
                }
            }
            true
        });
    }

    if gamepads.is_empty() {
        return None;
    }

    let display = gamepads.join(", ");
    let mut vars = HashMap::with_capacity(3);
    vars.insert("gamepad".into(), display.clone());
    if !serials.is_empty() {
        vars.insert("serial".into(), serials.join(", "));
    }
    if !batteries.is_empty() {
        vars.insert("battery".into(), batteries.join(", "));
    }
    Some((display, vars))
}
