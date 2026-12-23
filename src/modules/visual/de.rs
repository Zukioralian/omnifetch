use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // getenv bytes with trimmed &str views; only the winning value
    // is allocated. Presence-only probes do not allocate at all.
    let de = crate::utils::env_trimmed_str(c"XDG_CURRENT_DESKTOP")
        .or_else(|| crate::utils::env_trimmed_str(c"XDG_SESSION_DESKTOP"))
        .or_else(|| crate::utils::env_trimmed_str(c"CURRENT_DESKTOP"))
        .or_else(|| crate::utils::env_trimmed_str(c"SESSION_DESKTOP"))
        .or_else(|| crate::utils::env_trimmed_str(c"DESKTOP_SESSION"))
        .map(str::to_string)
        .or_else(|| crate::utils::env_trimmed_str(c"KDE_FULL_SESSION").map(|_| "KDE".to_string()))
        .or_else(|| {
            crate::utils::env_trimmed_str(c"GNOME_DESKTOP_SESSION_ID").map(|_| "GNOME".to_string())
        })
        .or_else(|| {
            crate::utils::env_trimmed_str(c"MATE_DESKTOP_SESSION_ID").map(|_| "MATE".to_string())
        })
        .or_else(|| {
            crate::utils::env_trimmed_str(c"TDE_FULL_SESSION").map(|_| "Trinity".to_string())
        })
        .or_else(|| crate::utils::env_trimmed_str(c"HYPRLAND_CMD").map(|_| "Hyprland".to_string()))
        .or_else(|| crate::utils::env_trimmed_str(c"SWAYSOCK").map(|_| "Sway".to_string()))
        .or_else(|| {
            crate::utils::env_trimmed_str(c"COSMIC_VERSION").map(|_| "COSMIC".to_string())
        })?;
    Some((de, HashMap::new()))
}
