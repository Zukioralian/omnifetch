use std::collections::HashMap;
use std::path::Path;

fn shell_from_passwd() -> Option<String> {
    let uid = unsafe { libc::getuid() };
    let mut uid_buf = [0u8; 24];
    let uid_s = crate::utils::u64_to_ascii(uid as u64, &mut uid_buf);
    let mut buf = [0u8; 4096];
    let bytes = crate::utils::read_small_file(c"/etc/passwd", &mut buf)?;
    let content = std::str::from_utf8(bytes).ok()?;
    for line in content.lines() {
        let mut fields = line.split(':');
        let _name = fields.next()?;
        let _pw = fields.next()?;
        if fields.next() == Some(uid_s)
            && let Some(sh) = fields.nth(3)
        {
            let sh = sh.trim();
            if !sh.is_empty() {
                return Some(sh.to_string());
            }
        }
    }
    None
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let shell = crate::utils::env_trimmed(c"SHELL")
        .or_else(shell_from_passwd)
        // Shared getpwuid snapshot with users.
        .or_else(|| crate::utils::passwd_entry().shell.clone())?;
    let path = Path::new(&shell);
    let name = path.file_name()?.to_string_lossy().to_string();
    if name.is_empty() {
        None
    } else {
        Some((name, HashMap::new()))
    }
}
