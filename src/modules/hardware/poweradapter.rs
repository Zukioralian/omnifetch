use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Shared power_supply snapshot with battery (scan + type).
    let dirfd = crate::utils::power_supply_dirfd();
    let mut displays = Vec::new();
    let mut vars = HashMap::with_capacity(6);
    let mut line = [0u8; 128];
    let read = |name: &[u8], suffix: &[u8], line: &mut [u8; 128]| -> Option<String> {
        crate::utils::read_line_at(dirfd, name, suffix, line)
            .map(|n| String::from_utf8_lossy(&line[..n]).into_owned())
    };

    for entry in crate::utils::power_supplies() {
        let name = entry.name.as_bytes();
        let kind = entry.kind.trim();
        let is_adapter = [
            "mains",
            "usb",
            "usb_c",
            "usb_pd",
            "usb_cdp",
            "usb_dcp",
            "usb_type_c",
        ]
        .iter()
        .any(|candidate| kind.eq_ignore_ascii_case(candidate));
        if !is_adapter {
            continue;
        }
        let online = read(name, b"/online", &mut line).unwrap_or_default();
        if online.trim() != "1" {
            continue;
        }
        if let Some(present) = read(name, b"/present", &mut line)
            && present.trim() == "0"
        {
            continue;
        }
        if let Some(scope) = read(name, b"/scope", &mut line)
            && scope.trim().eq_ignore_ascii_case("Device")
        {
            continue;
        }

        let label = if kind.eq_ignore_ascii_case("mains") {
            "AC"
        } else {
            "USB-C"
        };
        let mut display = label.to_string();
        let watts = read(name, b"/power_now", &mut line)
            .or_else(|| read(name, b"/input_power_limit", &mut line))
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|&w| w > 0)
            .map(|w| w / 1_000_000);

        if let Some(w) = watts
            && w > 0
        {
            display = format!("{} ({} W)", label, w);
        }
        displays.push(display);

        if vars.is_empty() {
            vars.insert("online".into(), "true".into());
            vars.insert("type".into(), kind.trim().to_string());
            if let Some(w) = watts {
                vars.insert("wattage".into(), w.to_string());
            }
            if let Some(m) =
                read(name, b"/manufacturer", &mut line).filter(|s| !s.trim().is_empty())
            {
                vars.insert("manufacturer".into(), m.trim().to_string());
            }
            if let Some(m) = read(name, b"/model_name", &mut line).filter(|s| !s.trim().is_empty())
            {
                vars.insert("model".into(), m.trim().to_string());
            }
            if let Some(s) =
                read(name, b"/serial_number", &mut line).filter(|s| !s.trim().is_empty())
            {
                vars.insert("serial".into(), s.trim().to_string());
            }
        }
    }

    if displays.is_empty() {
        None
    } else {
        Some((displays.join(", "), vars))
    }
}
