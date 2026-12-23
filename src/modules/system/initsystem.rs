use std::collections::HashMap;
use std::fs;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // /proc/1/exe is a magic link to the executed file itself (not to
    // a symlink that was used to launch it), so the basename of its
    // readlink target is the init binary name -- the same name
    // canonicalize produced, without resolving every path component.
    // A " (deleted)" suffix means the binary was replaced; canonicalize
    // failed then and the stat fallback ran, so keep that behavior.
    let mut target = [0u8; 512];
    let n = unsafe {
        libc::readlink(
            c"/proc/1/exe".as_ptr(),
            target.as_mut_ptr() as *mut libc::c_char,
            target.len(),
        )
    };
    let name = if n > 0 && (n as usize) < target.len() {
        let target = &target[..n as usize];
        if target.ends_with(b" (deleted)") {
            None
        } else {
            let base = target
                .rsplit(|&b| b == b'/')
                .find(|part| !part.is_empty())
                .unwrap_or(target);
            Some(String::from_utf8_lossy(base).into_owned())
        }
    } else {
        None
    };
    let name = match name {
        Some(name) if !name.is_empty() => name,
        _ => {
            let mut buf = [0u8; 4096];
            let stat = crate::utils::read_file_bytes(b"/proc/1/stat", &mut buf)
                .and_then(|n| std::str::from_utf8(&buf[..n]).ok().map(str::to_owned));
            if let Some(stat) = stat {
                if let (Some(l), Some(r)) = (stat.find('('), stat.rfind(')')) {
                    stat[l + 1..r].to_string()
                } else {
                    "systemd".to_string()
                }
            } else if let Ok(target) = fs::canonicalize("/sbin/init") {
                // Keep canonicalize here: /sbin/init is a real symlink
                // chain (alternatives -> busybox/systemd), and the
                // resolved basename is the reported name. A plain
                // readlink would report the intermediate link name.
                target.file_name()?.to_string_lossy().to_string()
            } else {
                "systemd".to_string()
            }
        }
    };
    Some((name, HashMap::new()))
}
