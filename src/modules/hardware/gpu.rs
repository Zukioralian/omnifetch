use std::collections::HashMap;

fn read_gpu_file(path: &str) -> Option<String> {
    let mut buf = [0u8; 8192];
    let n = crate::utils::read_file_bytes(path.as_bytes(), &mut buf)?;
    if n == buf.len() {
        return crate::utils::read_to_string(path);
    }
    std::str::from_utf8(&buf[..n]).ok().map(str::to_owned)
}

fn resolve_gpu_name(pci_addr: &str, vendor: &str, device: &str) -> String {
    // 1. NVIDIA procfs
    if vendor == "0x10de" {
        let nv_info = format!("/proc/driver/nvidia/gpus/{}/information", pci_addr);
        if let Some(content) = read_gpu_file(&nv_info) {
            for line in content.lines() {
                if let Some(model) = line.strip_prefix("Model:") {
                    let m = model.trim();
                    if !m.is_empty() {
                        return m.to_string();
                    }
                }
            }
        }
    }

    // 2. udev database
    let udev_path = format!("/run/udev/data/+pci:{}", pci_addr);
    if let Some(content) = read_gpu_file(&udev_path) {
        for line in content.lines() {
            if let Some(model) = line.strip_prefix("E:ID_MODEL_FROM_DATABASE=") {
                let m = model.trim();
                if !m.is_empty() {
                    return m.to_string();
                }
            }
        }
    }

    let vendor_name = match vendor {
        "0x10de" => "NVIDIA GPU",
        "0x1002" => "AMD Radeon GPU",
        "0x8086" => "Intel Graphics",
        "0x1af4" => "Virtio GPU",
        "0x1234" => "QEMU VGA",
        "0x15ad" => "VMware SVGA",
        _ => "Display Controller",
    };
    format!("{} [{}:{}]", vendor_name, vendor, device)
}

/// What we can honestly tell about a PCI display device from the
/// vendor, class and address already in the shared PCI snapshot.
/// `Unknown` devices are never hidden by the hide options: an AMD
/// APU and an AMD discrete card look identical at this level, and
/// hiding the wrong GPU is worse than showing both.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum GpuKind {
    Integrated,
    Discrete,
    Unknown,
}

fn classify_gpu(vendor: &str, class: &[u8], pci_addr: &str) -> GpuKind {
    // The CPU-integrated GPU sits on the root bus at 00:02.0
    // (Intel iGPU / AMD APU); a discrete card hangs off a root port
    // and gets its own bus number, so this slot is a reliable tell.
    if pci_addr.ends_with("00:02.0") && matches!(vendor, "0x8086" | "0x1002") {
        return GpuKind::Integrated;
    }
    match vendor {
        // No integrated NVIDIA part exists on x86 PCI (Tegra is not
        // enumerated this way).
        "0x10de" => GpuKind::Discrete,
        // Intel 3D-controller class is a discrete part (DG1/Arc in
        // that mode); an Intel VGA device off the root slot could
        // be Arc or an iGPU on an unusual board, so it stays
        // unknown rather than guessed.
        "0x8086" if class.starts_with(b"0x0302") => GpuKind::Discrete,
        _ => GpuKind::Unknown,
    }
}

fn gpu_hidden(kind: GpuKind, hide_integrated: bool, hide_discrete: bool) -> bool {
    match kind {
        GpuKind::Integrated => hide_integrated,
        GpuKind::Discrete => hide_discrete,
        GpuKind::Unknown => false,
    }
}

#[allow(dead_code)] // default-options entry point (AGENTS.md module contract)
pub fn collect() -> Option<(String, HashMap<String, String>)> {
    collect_with_options(false, false)
}

pub fn collect_with_options(
    hide_integrated: bool,
    hide_discrete: bool,
) -> Option<(String, HashMap<String, String>)> {
    let mut gpus = Vec::new();
    let mut vars = HashMap::with_capacity(3);
    let mut saw_pci_gpu = false;
    let dirfd = crate::utils::pci_dirfd();

    // Shared PCI snapshot with gpudriver (one scan, class and driver
    // resolved once); vendor/device are still read only here.
    for device in crate::utils::pci_devices() {
        if !device.class.starts_with(b"0x03") {
            continue;
        }
        let pci_addr = &device.name;
        // Skip auxiliary display (subclass 0x80 with function > 0)
        if device.class.starts_with(b"0x0380")
            && let Some((_, func)) = pci_addr.rsplit_once('.')
            && func != "0"
        {
            continue;
        }
        let mut vbuf = [0u8; 128];
        let vendor = crate::utils::read_line_at(dirfd, pci_addr.as_bytes(), b"/vendor", &mut vbuf)
            .map(|n| String::from_utf8_lossy(&vbuf[..n]).into_owned())
            .unwrap_or_default();
        let device_id =
            crate::utils::read_line_at(dirfd, pci_addr.as_bytes(), b"/device", &mut vbuf)
                .map(|n| String::from_utf8_lossy(&vbuf[..n]).into_owned())
                .unwrap_or_default();
        saw_pci_gpu = true;
        if gpu_hidden(
            classify_gpu(vendor.trim(), &device.class, pci_addr),
            hide_integrated,
            hide_discrete,
        ) {
            continue;
        }
        let gpu_name = resolve_gpu_name(pci_addr, vendor.trim(), device_id.trim());

        let gpu_type = if pci_addr.ends_with("00:02.0")
            || (vendor.trim() == "0x8086" && !device.class.starts_with(b"0x0302"))
        {
            "Integrated"
        } else {
            "Discrete"
        };

        gpus.push(gpu_name.clone());
        if vars.is_empty() {
            vars.insert("name".into(), gpu_name);
            vars.insert("type".into(), gpu_type.into());
            if let Some(drv) = &device.driver {
                vars.insert("driver".into(), drv.clone());
            }
        }
    }

    // Fallback to /sys/class/drm/card* for non-PCI GPUs (ARM/OF/simple-framebuffer).
    // Not when PCI GPUs exist but the hide options filtered them all
    // out: resurrecting them through DRM would defeat the option.
    if gpus.is_empty() && !saw_pci_gpu {
        for entry in crate::utils::drm_entries() {
            if !entry.is_connector
                && let Some(drv) = entry.driver()
            {
                gpus.push(format!("{} ({})", entry.name, drv));
                if vars.is_empty() {
                    vars.insert("name".into(), gpus[0].clone());
                    vars.insert("driver".into(), drv.to_string());
                }
            }
        }
    }

    if gpus.is_empty() {
        None
    } else if !crate::modules::collect_needs_vars() {
        Some((gpus.join(", "), HashMap::new()))
    } else {
        Some((gpus.join(", "), vars))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_classification_is_conservative() {
        // Root-slot iGPUs.
        assert_eq!(
            classify_gpu("0x8086", b"0x030000", "0000:00:02.0"),
            GpuKind::Integrated
        );
        assert_eq!(
            classify_gpu("0x1002", b"0x030000", "0000:00:02.0"),
            GpuKind::Integrated
        );
        // Discrete NVIDIA anywhere, Intel 3D controller.
        assert_eq!(
            classify_gpu("0x10de", b"0x030000", "0000:01:00.0"),
            GpuKind::Discrete
        );
        assert_eq!(
            classify_gpu("0x8086", b"0x030200", "0000:03:00.0"),
            GpuKind::Discrete
        );
        // AMD off the root slot (APU or card), Intel Arc as VGA,
        // virtual GPUs: unknown, and unknown is never hidden.
        for (vendor, addr) in [
            ("0x1002", "0000:05:00.0"),
            ("0x8086", "0000:03:00.0"),
            ("0x1af4", "0000:00:02.0"),
            ("0x1234", "0000:00:01.0"),
        ] {
            let kind = classify_gpu(vendor, b"0x030000", addr);
            assert_eq!(kind, GpuKind::Unknown, "{vendor} {addr}");
            assert!(!gpu_hidden(kind, true, true));
        }
        assert!(gpu_hidden(GpuKind::Integrated, true, false));
        assert!(!gpu_hidden(GpuKind::Integrated, false, true));
        assert!(gpu_hidden(GpuKind::Discrete, false, true));
        assert!(!gpu_hidden(GpuKind::Discrete, true, false));
    }
}
