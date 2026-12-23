use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let loc = [c"LC_ALL", c"LC_MESSAGES", c"LANG"]
        .iter()
        .find_map(|name| {
            crate::utils::env_bytes(name)
                .filter(|s| !s.is_empty())
                .and_then(|s| std::str::from_utf8(s).ok())
        })
        // No locale variables: POSIX default, as fastfetch shows.
        .unwrap_or("C")
        .to_string();
    let mut vars = HashMap::with_capacity(1);
    vars.insert("locale".into(), loc.clone());
    Some((loc, vars))
}
