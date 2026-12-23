use super::read_smbios_value;
use std::collections::HashMap;
use std::fs;

fn chassis_type_to_string(code: u32) -> &'static str {
    match code & 0x7F {
        1 => "Other",
        2 => "Unknown",
        3 => "Desktop",
        4 => "Low Profile Desktop",
        5 => "Pizza Box",
        6 => "Mini Tower",
        7 => "Tower",
        8 => "Portable",
        9 => "Laptop",
        10 => "Notebook",
        11 => "Hand Held",
        12 => "Docking Station",
        13 => "All in One",
        14 => "Sub Notebook",
        15 => "Space-saving",
        16 => "Lunch Box",
        17 => "Main Server Chassis",
        18 => "Expansion Chassis",
        19 => "SubChassis",
        20 => "Bus Expansion Chassis",
        21 => "Peripheral Chassis",
        22 => "RAID Chassis",
        23 => "Rack Mount Chassis",
        24 => "Sealed-case PC",
        25 => "Multi-system Chassis",
        26 => "Compact PCI",
        27 => "Advanced TCA",
        28 => "Blade",
        29 => "Blade Enclosure",
        30 => "Tablet",
        31 => "Convertible",
        32 => "Detachable",
        33 => "IoT Gateway",
        34 => "Embedded PC",
        35 => "Mini PC",
        36 => "Stick PC",
        _ => "Unknown",
    }
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let code = if let Some(s) = read_smbios_value("chassis_type") {
        s.parse::<u32>().ok()?
    } else if let Ok(bytes) = fs::read("/sys/firmware/devicetree/base/chassis-type")
        .or_else(|_| fs::read("/proc/device-tree/chassis-type"))
    {
        if bytes.len() >= 4 {
            u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
        } else {
            return None;
        }
    } else {
        return None;
    };

    let name = chassis_type_to_string(code);
    let mut vars = HashMap::with_capacity(4);
    vars.insert("type".into(), name.to_string());
    if let Some(vendor) = read_smbios_value("chassis_vendor") {
        vars.insert("vendor".into(), vendor);
    }
    if let Some(version) = read_smbios_value("chassis_version") {
        vars.insert("version".into(), version);
    }
    if let Some(serial) = read_smbios_value("chassis_serial") {
        vars.insert("serial".into(), serial);
    }
    Some((name.to_string(), vars))
}
