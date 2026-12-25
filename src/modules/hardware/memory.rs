use crate::utils;
use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Parsed meminfo snapshot shared with swap/physicalmemory.
    let info = utils::meminfo()?;
    let total = info.total;
    let mut available = info.available;

    if total == 0 {
        return None;
    }
    if available == 0 {
        available = (info.mem_free + info.buffers + info.cached + info.sreclaimable)
            .saturating_sub(info.shmem);
    }

    let used = total.saturating_sub(available);
    let pct = ((used as u128 * 100 + (total as u128 / 2)) / total as u128) as u64;
    let mut pct_buf = [0u8; 24];
    let pct_s = utils::u64_to_ascii(pct, &mut pct_buf).to_owned();

    let used_fmt = utils::format_bytes(used);
    let total_fmt = utils::format_bytes(total);
    let free_fmt = utils::format_bytes(available);
    let mut display =
        String::with_capacity(used_fmt.len() + 3 + total_fmt.len() + 2 + pct_s.len() + 2);
    display.push_str(&used_fmt);
    display.push_str(" / ");
    display.push_str(&total_fmt);
    display.push_str(" (");
    display.push_str(&pct_s);
    display.push_str("%)");

    if !crate::modules::collect_needs_vars() {
        return Some((display, HashMap::new()));
    }

    let mut vars = HashMap::with_capacity(10);
    vars.insert("u".into(), used_fmt.clone());
    vars.insert("used".into(), used_fmt);
    vars.insert("t".into(), total_fmt.clone());
    vars.insert("total".into(), total_fmt);
    vars.insert("f".into(), free_fmt.clone());
    vars.insert("available".into(), free_fmt.clone());
    vars.insert("a".into(), free_fmt.clone());
    vars.insert("free".into(), free_fmt);
    vars.insert("p".into(), pct_s.clone());
    vars.insert("pct".into(), pct_s);

    Some((display, vars))
}
