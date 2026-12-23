use std::collections::HashMap;
use std::fs::File;
use std::io::Read;

fn read_dmi() -> Option<Vec<u8>> {
    let mut f = File::open("/sys/firmware/dmi/tables/DMI").ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn u16_at(dmi: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*dmi.get(i)?, *dmi.get(i + 1)?]))
}

fn u32_at(dmi: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *dmi.get(i)?,
        *dmi.get(i + 1)?,
        *dmi.get(i + 2)?,
        *dmi.get(i + 3)?,
    ]))
}

fn meminfo_total() -> Option<u64> {
    // Parsed meminfo snapshot shared with memory/swap. The previous
    // reader returned None when MemTotal was missing/unparseable;
    // a zero total here is the same signal.
    let total = crate::utils::meminfo()?.total;
    if total == 0 { None } else { Some(total) }
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut slots = 0u32;
    let mut total_mb = 0u64;
    let mut speed = 0u16;
    let mut mem_type = String::new();

    if let Some(udev) = crate::utils::read_to_string("/run/udev/data/+dmi:id") {
        let mut total_bytes = 0u64;
        for line in udev.lines() {
            let Some(rest) = line.strip_prefix("E:MEMORY_DEVICE_") else {
                continue;
            };
            if let Some((_, val)) = rest.split_once("_SIZE=") {
                if let Ok(b) = val.trim().parse::<u64>()
                    && b > 0
                {
                    slots += 1;
                    total_bytes += b;
                }
            } else if speed == 0 {
                if let Some((_, val)) = rest.split_once("_SPEED_MTS=") {
                    speed = val.trim().parse::<u16>().unwrap_or(0);
                }
            } else if mem_type.is_empty()
                && let Some((_, val)) = rest.split_once("_TYPE=")
            {
                let t = val.trim();
                if !t.is_empty() && t != "Unknown" {
                    mem_type = t.to_string();
                }
            }
        }
        total_mb = total_bytes / (1024 * 1024);
    }

    if total_mb == 0
        && let Some(dmi) = read_dmi()
    {
        let mut i = 0;
        while i + 4 <= dmi.len() {
            let kind = dmi[i];
            let len = dmi[i + 1] as usize;
            if len < 4 || i + len > dmi.len() {
                break;
            }
            if kind == 17
                && len >= 0x15
                && let Some(size) = u16_at(&dmi, i + 0x0C)
                && size != 0
                && (size & 0x7FFF) != 0
            {
                slots += 1;
                let mb = if size == 0x7FFF {
                    u32_at(&dmi, i + 0x1C).map(|v| (v & 0x7FFF_FFFF) as u64)
                } else if (size & 0x8000) != 0 {
                    Some(((size & 0x7FFF) as u64) / 1024)
                } else {
                    Some(size as u64)
                };
                total_mb += mb.unwrap_or(0);
                if let Some(sp) = u16_at(&dmi, i + 0x15)
                    && sp > speed
                {
                    speed = sp;
                }
                if mem_type.is_empty()
                    && let Some(t) = dmi.get(i + 0x12)
                {
                    mem_type = match *t {
                        0x18 => "DDR3".into(),
                        0x1A => "DDR4".into(),
                        0x22 => "DDR5".into(),
                        0x1B => "LPDDR3".into(),
                        0x1E => "LPDDR4".into(),
                        0x23 => "LPDDR5".into(),
                        _ => String::new(),
                    };
                }
            }
            // Skip the formatted area and the following string table.
            let mut j = i + len;
            loop {
                if j + 1 >= dmi.len() {
                    j = dmi.len();
                    break;
                }
                if dmi[j] == 0 && dmi[j + 1] == 0 {
                    j += 2;
                    break;
                }
                j += 1;
            }
            i = j;
        }
    }

    let mut vars = HashMap::with_capacity(6);
    if slots > 0 && total_mb > 0 {
        let bytes = total_mb * 1024 * 1024;
        let freed = crate::utils::format_bytes(bytes);
        let mut display = format!(
            "{} ({} slot{})",
            freed,
            slots,
            if slots == 1 { "" } else { "s" }
        );
        if speed > 0 {
            display.push_str(&format!(" @ {} MT/s", speed));
        }
        vars.insert("total".into(), freed.clone());
        vars.insert("t".into(), freed.clone());
        vars.insert("bytes".into(), bytes.to_string());
        vars.insert("slots".into(), slots.to_string());
        vars.insert("speed".into(), speed.to_string());
        if !mem_type.is_empty() {
            vars.insert("type".into(), mem_type);
        }
        return Some((display, vars));
    }

    let total = meminfo_total()?;
    let freed = crate::utils::format_bytes(total);
    vars.insert("total".into(), freed.clone());
    vars.insert("t".into(), freed.clone());
    vars.insert("bytes".into(), total.to_string());
    vars.insert("slots".into(), "0".into());
    Some((freed, vars))
}
