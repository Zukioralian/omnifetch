use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Shared DRM connector snapshot with display/monitor.
    let mut modes = Vec::new();
    for entry in crate::utils::drm_entries() {
        if entry.is_connector
            && entry.active
            && let Some(mode) = &entry.mode
        {
            let m = mode.trim();
            if !m.is_empty() {
                modes.push(m.to_string());
            }
        }
    }
    if modes.is_empty() {
        return None;
    }
    let res = modes.join(", ");
    let mut vars = HashMap::with_capacity(1);
    vars.insert("res".into(), res.clone());
    Some((res, vars))
}
