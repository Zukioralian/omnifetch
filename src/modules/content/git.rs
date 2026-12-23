use crate::utils::read_to_string;
use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let head = read_to_string(".git/HEAD")?;
    let branch = head
        .trim()
        .strip_prefix("ref: refs/heads/")
        .unwrap_or("detached");
    Some((branch.to_string(), HashMap::new()))
}
