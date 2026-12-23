use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Shared getpwuid snapshot with shell.
    let user = match &crate::utils::passwd_entry().name {
        Some(name) => name.clone(),
        None => crate::utils::env_string(c"USER").unwrap_or_else(|| "user".to_string()),
    };
    let mut vars = HashMap::with_capacity(1);
    vars.insert("user".into(), user.clone());
    Some((user, vars))
}
