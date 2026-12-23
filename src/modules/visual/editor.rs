use std::collections::HashMap;
use std::path::Path;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let ed = crate::utils::env_trimmed_str(c"VISUAL")
        .or_else(|| crate::utils::env_trimmed_str(c"EDITOR"))?;
    let bin = ed.split_whitespace().next()?;
    let name = Path::new(bin).file_name()?.to_string_lossy().to_string();
    if name.is_empty() {
        None
    } else {
        Some((name, HashMap::new()))
    }
}
