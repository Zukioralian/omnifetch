use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Shared parsed /proc/bus/input/devices snapshot with keyboard/mouse.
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
    for device in devices {
        if device.has_handlers && (device.block_contains_mouse || device.block_contains_event) {
            for line in &device.name_lines {
                // trim_start_matches repeats the pattern, as before.
                let name = line.trim_start_matches("N: Name=").trim().trim_matches('"');
                let lower = name.to_lowercase();
                if lower.contains("touchpad")
                    || lower.contains("trackpad")
                    || lower.contains("synaptics")
                    || lower.contains("syna")
                    || lower.contains("elan")
                    || lower.contains("pnp0c50")
                    || lower.contains("alps")
                {
                    let mut vars = HashMap::with_capacity(1);
                    vars.insert("touchpad".into(), name.to_string());
                    return Some((name.to_string(), vars));
                }
            }
        }
    }
    None
}
