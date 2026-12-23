use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Shared DRM connector snapshot with resolution/monitor.
    let mut displays = Vec::new();
    for entry in crate::utils::drm_entries() {
        if entry.is_connector && entry.active {
            let connector = entry
                .name
                .split_once('-')
                .map(|(_, c)| c)
                .unwrap_or(&entry.name);
            let label = entry.edid_name().unwrap_or(connector);
            match &entry.mode {
                Some(mode) => displays.push(format!("{} @ {}", label, mode.trim())),
                None => displays.push(label.to_string()),
            }
        }
    }

    if displays.is_empty() {
        None
    } else {
        let display = displays.join(", ");
        let mut vars = HashMap::with_capacity(1);
        vars.insert("display".into(), display.clone());
        Some((display, vars))
    }
}
