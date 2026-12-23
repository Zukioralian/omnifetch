use super::read_smbios_value;
use crate::utils::read_first_line;
use std::collections::HashMap;

fn read_dt(path: &str) -> Option<String> {
    read_first_line(path)
        .map(|s| {
            s.trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace())
                .to_string()
        })
        .filter(|s| !s.is_empty())
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut vendor = read_smbios_value("board_vendor").unwrap_or_default();
    let name = read_smbios_value("board_name")
        .or_else(|| read_dt("/sys/firmware/devicetree/base/smbios/smbios/baseboard/product"))
        .or_else(|| read_dt("/sys/firmware/devicetree/base/board"))
        .or_else(|| {
            read_dt("/sys/firmware/devicetree/base/compatible").and_then(|c| {
                let first = c.split('\0').next().unwrap_or("");
                if let Some((v, m)) = first.split_once(',') {
                    if vendor.is_empty() {
                        vendor = v.to_string();
                    }
                    Some(m.to_string())
                } else if !first.is_empty() {
                    Some(first.to_string())
                } else {
                    None
                }
            })
        })?;

    let display = if vendor.is_empty() {
        name.clone()
    } else {
        format!("{} {}", vendor, name)
    };
    let mut vars = HashMap::with_capacity(4);
    vars.insert("name".into(), name);
    vars.insert("vendor".into(), vendor);
    if let Some(v) = read_smbios_value("board_version") {
        vars.insert("version".into(), v);
    }
    if let Some(v) = read_smbios_value("board_serial") {
        vars.insert("serial".into(), v);
    }
    Some((display, vars))
}
