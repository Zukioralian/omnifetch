use crate::utils::read_first_line;
use std::collections::HashMap;
use std::fs;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    if fs::metadata("/sys/class/tpm/tpm0").is_ok() {
        let major = read_first_line("/sys/class/tpm/tpm0/tpm_version_major");
        let version = match major.as_deref() {
            Some("1") => "1.2".to_string(),
            Some("2") => "2.0".to_string(),
            Some(v) if !v.is_empty() => v.to_string(),
            _ => "2.0".to_string(),
        };
        let desc = read_first_line("/sys/class/tpm/tpm0/device/description")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("TPM {}", version));
        let mut vars = HashMap::with_capacity(1);
        vars.insert("version".into(), version);
        Some((desc, vars))
    } else {
        None
    }
}
