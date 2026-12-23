use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let v = env!("CARGO_PKG_VERSION").to_string();
    let mut vars = HashMap::with_capacity(1);
    vars.insert("version".into(), v.clone());
    Some((v, vars))
}
