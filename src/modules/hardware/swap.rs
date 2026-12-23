use crate::utils::{self, parse_u64_bytes, read_small_file};
use std::collections::HashMap;

fn collect_proc_swaps() -> Option<(u64, u64)> {
    let mut buf = [0u8; 4096];
    let bytes = read_small_file(c"/proc/swaps", &mut buf)?;
    let mut total_kib = 0u64;
    let mut used_kib = 0u64;
    let mut found = false;

    for (idx, line) in bytes.split(|&b| b == b'\n').enumerate() {
        if idx == 0 || line.is_empty() {
            continue;
        }
        // Format: Filename Type Size Used Priority
        let mut cols = line
            .split(|&b| b == b' ' || b == b'\t')
            .filter(|s| !s.is_empty());
        let _name = cols.next()?;
        let _stype = cols.next()?;
        let size = cols.next().and_then(parse_u64_bytes)?;
        let used = cols.next().and_then(parse_u64_bytes)?;
        total_kib += size;
        used_kib += used;
        found = true;
    }

    if found && total_kib > 0 {
        Some((used_kib * 1024, total_kib * 1024))
    } else {
        None
    }
}

fn collect_meminfo() -> Option<(u64, u64)> {
    // Parsed meminfo snapshot shared with memory/physicalmemory.
    let info = crate::utils::meminfo()?;
    if info.swap_total == 0 {
        None
    } else {
        Some((
            info.swap_total.saturating_sub(info.swap_free),
            info.swap_total,
        ))
    }
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let (used, total) = collect_proc_swaps().or_else(collect_meminfo)?;
    let pct = ((used as f64 / total as f64) * 100.0).round() as u64;

    let used_fmt = utils::format_bytes(used);
    let total_fmt = utils::format_bytes(total);
    let mut display = String::with_capacity(used_fmt.len() + total_fmt.len() + 10);
    display.push_str(&used_fmt);
    display.push_str(" / ");
    display.push_str(&total_fmt);
    display.push_str(" (");
    let mut pct_buf = [0u8; 24];
    display.push_str(utils::u64_to_ascii(pct, &mut pct_buf));
    display.push_str("%)");

    let mut vars = HashMap::with_capacity(3);
    vars.insert("used".into(), used_fmt);
    vars.insert("total".into(), total_fmt);
    vars.insert("pct".into(), pct.to_string());
    Some((display, vars))
}
