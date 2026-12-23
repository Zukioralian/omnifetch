use crate::utils::read_to_string;
use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    if let Some(content) = read_to_string("/proc/asound/cards") {
        for line in content.lines() {
            if let Some((_, rest)) = line.split_once("]: ") {
                let name = rest.trim().to_string();
                let mut vars = HashMap::with_capacity(1);
                vars.insert("sound".into(), name.clone());
                return Some((name, vars));
            }
        }
    }
    None
}
