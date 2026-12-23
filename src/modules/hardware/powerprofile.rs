use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let profile = crate::utils::read_first_line("/sys/firmware/acpi/platform_profile")?;
    if profile.is_empty() {
        return None;
    }
    let mut vars = HashMap::with_capacity(2);
    vars.insert("profile".into(), profile.clone());
    vars.insert("p".into(), profile.clone());
    Some((profile, vars))
}
