use std::collections::HashMap;

fn is_rfkill_blocked() -> bool {
    let mut found_bt = false;
    let mut blocked = true;
    let mut line = [0u8; 64];
    let opened = crate::utils::scan_dir_while(c"/sys/class/rfkill", |name, dirfd| {
        let is_bt = crate::utils::read_line_at(dirfd, name, b"/type", &mut line)
            .map(|n| &line[..n] == b"bluetooth")
            .unwrap_or(false);
        if is_bt {
            found_bt = true;
            let soft = crate::utils::read_line_at(dirfd, name, b"/soft", &mut line)
                .map(|n| &line[..n] == b"1")
                .unwrap_or(false);
            if !soft {
                let hard = crate::utils::read_line_at(dirfd, name, b"/hard", &mut line)
                    .map(|n| &line[..n] == b"1")
                    .unwrap_or(false);
                if !hard {
                    blocked = false;
                    return false;
                }
            }
        }
        true
    });
    opened && found_bt && blocked
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    if is_rfkill_blocked() {
        return None;
    }
    // Shared /sys/class/bluetooth scan with bluetoothradio: any entry
    // is either an adapter (no ':') or a device (with ':').
    if !crate::utils::bluetooth_names().is_empty() {
        let mut vars = HashMap::with_capacity(1);
        vars.insert("bluetooth".into(), "Enabled".into());
        return Some(("Enabled".into(), vars));
    }
    None
}
