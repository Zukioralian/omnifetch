use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let release = crate::utils::uname_release()?.to_string();
    let mut vars = HashMap::with_capacity(1);
    vars.insert("release".into(), release.clone());
    Some((release, vars))
}
