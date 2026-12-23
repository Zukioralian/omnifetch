use std::collections::HashMap;
use std::fs;
use std::path::Path;

const EFI_GLOBAL_GUID: &str = "8be4df61-93ca-11d2-aa0d-00e098032b8c";

fn decode_efi_load_option_desc(data: &[u8]) -> Option<String> {
    // 4 bytes attributes (efivarfs header) + 4 bytes EFI_LOAD_OPTION.Attributes + 2 bytes FilePathListLength = 10
    if data.len() < 12 {
        return None;
    }
    let mut u16s = Vec::new();
    let mut i = 10;
    while i + 1 < data.len() {
        let ch = u16::from_le_bytes([data[i], data[i + 1]]);
        if ch == 0 {
            break;
        }
        u16s.push(ch);
        i += 2;
    }
    if u16s.is_empty() {
        None
    } else {
        String::from_utf16(&u16s).ok()
    }
}

/// Reads the optional EFI variable payloads.
///
/// `read()` on efivarfs calls into firmware and was measured to block for
/// ~970 ms on ~2% of reads. A worker thread cannot make this safe either:
/// a thread stuck in that uninterruptible call still delays process exit.
/// So the detailed payloads are opt-in and the default path only reports the
/// UEFI mode from a cheap `stat`.
fn read_efi_boot_info(efivars: &Path, vars: &mut HashMap<String, String>) -> Option<String> {
    if let Ok(sb) = fs::read(efivars.join(format!("SecureBoot-{}", EFI_GLOBAL_GUID)))
        && sb.len() >= 5
    {
        let enabled = if sb[4] == 1 { "enabled" } else { "disabled" };
        vars.insert("secure_boot".into(), enabled.into());
    }
    if let Ok(bc) = fs::read(efivars.join(format!("BootCurrent-{}", EFI_GLOBAL_GUID)))
        && bc.len() >= 6
    {
        let num = u16::from_le_bytes([bc[4], bc[5]]);
        let boot_var = format!("Boot{:04X}-{}", num, EFI_GLOBAL_GUID);
        if let Ok(opt) = fs::read(efivars.join(boot_var)) {
            return decode_efi_load_option_desc(&opt);
        }
    }
    None
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut vars = HashMap::with_capacity(3);
    if !crate::utils::efi_present() {
        if crate::utils::container_marker().is_some() {
            return None;
        }
        vars.insert("mode".into(), "BIOS / Legacy".into());
        return Some(("BIOS / Legacy".into(), vars));
    }

    vars.insert("mode".into(), "UEFI".into());
    let detailed = crate::utils::env_bytes(c"OMNIFETCH_EFIVARS")
        .is_some_and(|v| std::str::from_utf8(v).is_ok_and(|v| v != "0"));
    if detailed {
        let efivars = Path::new("/sys/firmware/efi/efivars");
        if efivars.is_dir()
            && let Some(name) = read_efi_boot_info(efivars, &mut vars)
        {
            vars.insert("name".into(), name.clone());
            return Some((format!("{} (UEFI)", name), vars));
        }
    }
    Some(("UEFI".into(), vars))
}
