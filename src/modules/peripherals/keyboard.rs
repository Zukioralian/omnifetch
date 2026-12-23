use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Shared parsed /proc/bus/input/devices snapshot with mouse/touchpad.
    collect_from_devices(crate::utils::input_devices()?)
}

// Kept as a testable entry point over explicit content.
#[allow(dead_code)]
pub fn collect_from_content(content: &str) -> Option<(String, HashMap<String, String>)> {
    collect_from_devices(&crate::utils::parse_input_devices(content))
}

fn collect_from_devices(
    devices: &[crate::utils::InputDevice],
) -> Option<(String, HashMap<String, String>)> {
    let mut keyboards = Vec::new();
    let mut serials = Vec::new();

    for device in devices {
        if device.ev_rep && device.key_a {
            // Last N: Name= line wins, as in the original line scan.
            if let Some(line) = device.name_lines.last() {
                let name = line
                    .strip_prefix("N: Name=")
                    .unwrap_or(line)
                    .trim()
                    .trim_matches('"');
                if !name.is_empty() && !keyboards.iter().any(|k| k == name) {
                    keyboards.push(name.to_string());
                    if let Some(u) = &device.uniq {
                        serials.push(u.clone());
                    }
                }
            }
        }
    }

    if keyboards.is_empty() {
        None
    } else {
        let display = keyboards.join(", ");
        let mut vars = HashMap::with_capacity(2);
        vars.insert("keyboard".into(), display.clone());
        if !serials.is_empty() {
            vars.insert("serial".into(), serials.join(", "));
        }
        Some((display, vars))
    }
}
