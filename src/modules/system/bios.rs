use super::read_smbios_value;
use crate::utils::read_first_line;
use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut vendor = read_smbios_value("bios_vendor").unwrap_or_default();
    let version = if let Some(v) = read_smbios_value("bios_version") {
        v
    } else {
        let uboot = read_first_line("/proc/device-tree/chosen/u-boot,version")
            .map(|s| {
                s.trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace())
                    .to_string()
            })
            .filter(|s| !s.is_empty())?;
        if vendor.is_empty() {
            vendor = "U-Boot".to_string();
        }
        uboot
    };
    let date = read_smbios_value("bios_date").unwrap_or_default();
    let release = read_smbios_value("bios_release");

    let bios_type = if crate::utils::efi_present()
        || crate::utils::exists_bytes(b"/sys/firmware/acpi/tables/UEFI")
    {
        "UEFI"
    } else {
        "BIOS"
    };

    let display = if date.is_empty() {
        format!("{} {}", vendor, version).trim().to_string()
    } else {
        format!("{} {} ({})", vendor, version, date)
            .trim()
            .to_string()
    };
    let mut vars = HashMap::with_capacity(5);
    vars.insert("vendor".into(), vendor);
    vars.insert("version".into(), version);
    vars.insert("date".into(), date);
    vars.insert("type".into(), bios_type.into());
    if let Some(rel) = release {
        vars.insert("release".into(), rel);
    }
    Some((display, vars))
}
