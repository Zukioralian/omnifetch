use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut drivers: Vec<String> = Vec::new();
    let dirfd = crate::utils::pci_dirfd();

    // Shared PCI snapshot with gpu (one scan, class and driver
    // resolved once); the module version is still read only here.
    for device in crate::utils::pci_devices() {
        if !device.class.starts_with(b"0x03") {
            continue;
        }
        if let Some(drv) = &device.driver {
            let mut vbuf = [0u8; 128];
            let item = match crate::utils::read_line_at(
                dirfd,
                device.name.as_bytes(),
                b"/driver/module/version",
                &mut vbuf,
            ) {
                Some(n) if n > 0 => format!("{} {}", drv, String::from_utf8_lossy(&vbuf[..n])),
                _ => drv.clone(),
            };
            if !drivers.contains(&item) {
                drivers.push(item);
            }
        }
    }

    if drivers.is_empty() {
        for entry in crate::utils::drm_entries() {
            if !entry.is_connector
                && let Some(drv) = entry.driver()
                && !drivers.iter().any(|d| d == drv)
            {
                drivers.push(drv.to_string());
            }
        }
    }

    if drivers.is_empty() {
        return None;
    }

    let display = drivers.join(", ");
    let mut vars = HashMap::with_capacity(1);
    vars.insert("driver".into(), display.clone());
    Some((display, vars))
}
