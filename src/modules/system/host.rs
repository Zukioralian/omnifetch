use super::read_smbios_value;
use crate::utils::read_first_line;
use std::collections::HashMap;

fn read_dt_string(path: &str) -> Option<String> {
    read_first_line(path)
        .map(|s| {
            s.trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace())
                .to_string()
        })
        .filter(|s| !s.is_empty())
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut name = read_smbios_value("product_name")
        .or_else(|| read_dt_string("/sys/firmware/devicetree/base/model"))
        .or_else(|| read_dt_string("/sys/firmware/devicetree/base/banner-name"));

    if name.is_none() {
        let distro = crate::utils::env_string(c"WSL_DISTRO_NAME")
            .or_else(|| crate::utils::env_string(c"WSL_DISTRO"));
        if let Some(distro) = distro {
            if !distro.is_empty() {
                name = Some(format!("Windows Subsystem for Linux ({})", distro));
            }
        } else if crate::utils::env_present(c"WSL_INTEROP") {
            name = Some("Windows Subsystem for Linux".to_string());
        }
    }

    let mut name = name?;
    if name.starts_with("Standard PC") {
        name = format!("KVM/QEMU {}", name);
    }

    let version = read_smbios_value("product_version").unwrap_or_default();

    let display = if version.is_empty() {
        name.clone()
    } else {
        format!("{} {}", name, version)
    };

    if !crate::modules::collect_needs_vars() {
        return Some((display, HashMap::new()));
    }

    let mut vars = HashMap::with_capacity(6);
    vars.insert("name".into(), name);
    vars.insert("version".into(), version);
    if let Some(v) = read_smbios_value("sys_vendor") {
        vars.insert("vendor".into(), v);
    }
    if let Some(v) = read_smbios_value("product_family") {
        vars.insert("family".into(), v);
    }
    if let Some(v) = read_smbios_value("product_sku") {
        vars.insert("sku".into(), v);
    }
    if let Some(v) = read_smbios_value("product_serial") {
        vars.insert("serial".into(), v);
    }
    Some((display, vars))
}
