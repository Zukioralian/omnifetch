use crate::utils;
use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Shared physical-disk snapshot with diskio (scan + device check).
    let dirfd = utils::block_dirfd();
    let mut disks = Vec::new();
    let mut line = [0u8; 128];
    for name in utils::physical_block_names() {
        if name.len() + 7 >= 256 {
            continue;
        }
        let size_sectors = utils::read_line_at(dirfd, name.as_bytes(), b"/size", &mut line)
            .and_then(|n| utils::parse_u64_bytes(&line[..n]))
            .unwrap_or(0);
        if size_sectors == 0 {
            continue;
        }
        let model = utils::read_line_at(dirfd, name.as_bytes(), b"/device/model", &mut line)
            .map(|n| String::from_utf8_lossy(&line[..n]).into_owned())
            .unwrap_or_else(|| name.clone());
        let size_bytes = size_sectors * 512;
        let mut display = String::with_capacity(model.trim().len() + 16);
        display.push_str(model.trim());
        display.push_str(" (");
        utils::format_bytes_into(&mut display, size_bytes);
        display.push(')');
        disks.push(display);
    }

    if disks.is_empty() {
        None
    } else {
        let display = disks.join(", ");
        let mut vars = HashMap::with_capacity(1);
        vars.insert("disks".into(), display.clone());
        Some((display, vars))
    }
}
