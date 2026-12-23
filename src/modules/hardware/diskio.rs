use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut dbuf = std::mem::MaybeUninit::<[u8; 16384]>::uninit();
    let heap_content;
    let content: &str = match crate::utils::read_small_file_uninit(c"/proc/diskstats", &mut dbuf) {
        Some(b) if b.len() < 16384 => std::str::from_utf8(b).ok()?,
        _ => {
            heap_content = crate::utils::read_to_string("/proc/diskstats")?;
            &heap_content
        }
    };
    // Shared physical-disk snapshot with physicaldisk.
    let physical = crate::utils::physical_block_names();
    let mut read_bytes = 0u64;
    let mut write_bytes = 0u64;
    for line in content.lines() {
        let mut it = line.split_ascii_whitespace();
        let Some(name) = it.nth(2) else { continue };
        // Physical whole disks only (virtual devices like loop/dm/zram have no /device).
        if name.starts_with("loop")
            || name.starts_with("dm-")
            || name.starts_with("zram")
            || name.starts_with("ram")
        {
            continue;
        }
        // Physical whole disks only: partitions/virtual devices have no
        // `device` entry under /sys/block/<name> (snapshot precomputed
        // that check; the length guard preserves the old stack limit).
        if name.len() + 7 >= 128 || !physical.iter().any(|disk| disk == name) {
            continue;
        }
        let (Some(sr_s), Some(sw_s)) = (it.nth(2), it.nth(3)) else {
            continue;
        };
        if let (Ok(sectors_read), Ok(sectors_written)) = (sr_s.parse::<u64>(), sw_s.parse::<u64>())
        {
            read_bytes += sectors_read * 512;
            write_bytes += sectors_written * 512;
        }
    }
    if read_bytes == 0 && write_bytes == 0 && content.is_empty() {
        return None;
    }
    let total = read_bytes + write_bytes;
    let read_fmt = crate::utils::format_bytes(read_bytes);
    let write_fmt = crate::utils::format_bytes(write_bytes);
    let mut display = String::with_capacity(read_fmt.len() + write_fmt.len() + 8);
    display.push_str("R: ");
    display.push_str(&read_fmt);
    display.push_str(" / W: ");
    display.push_str(&write_fmt);
    let mut vars = HashMap::with_capacity(5);
    vars.insert("read".into(), read_fmt);
    vars.insert("write".into(), write_fmt);
    vars.insert("total".into(), crate::utils::format_bytes(total));
    vars.insert("read_bytes".into(), read_bytes.to_string());
    vars.insert("write_bytes".into(), write_bytes.to_string());
    Some((display, vars))
}
