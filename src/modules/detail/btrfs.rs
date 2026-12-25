use std::collections::HashMap;
use std::ffi::CString;
use std::mem::MaybeUninit;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Shared /proc/mounts snapshot with disk (/proc/self/mounts is
    // the same file).
    let mounts: &str = std::str::from_utf8(crate::utils::mounts_bytes()?).ok()?;
    for line in mounts.lines() {
        let mut fields = line.split(' ');
        let Some(_source) = fields.next() else {
            continue;
        };
        let Some(mount) = fields.next() else {
            continue;
        };
        if fields.next() != Some("btrfs") {
            continue;
        }
        let mount = mount.replace("\\040", " ");
        let c_mount = CString::new(mount.as_bytes()).ok()?;
        let mut stat: MaybeUninit<libc::statfs> = MaybeUninit::uninit();
        let rc = unsafe {
            crate::utils::raw_sys::sys_statfs(c_mount.as_ptr() as *const u8, stat.as_mut_ptr())
        };
        if rc != 0 {
            continue;
        }
        let stat = unsafe { stat.assume_init() };
        let block = if stat.f_frsize > 0 {
            stat.f_frsize as u64
        } else {
            stat.f_bsize as u64
        };
        let total = stat.f_blocks * block;
        let free = stat.f_bfree * block;
        let avail = stat.f_bavail * block;
        if total == 0 {
            continue;
        }
        let used = total - free;
        let pct = used as f64 * 100.0 / total as f64;
        let used_fmt = crate::utils::format_bytes(used);
        let total_fmt = crate::utils::format_bytes(total);
        let mut vars = HashMap::with_capacity(8);
        vars.insert("used".into(), used_fmt.clone());
        vars.insert("total".into(), total_fmt.clone());
        vars.insert("free".into(), crate::utils::format_bytes(avail));
        vars.insert("pct".into(), format!("{:.1}", pct));
        vars.insert("mount".into(), mount.clone());
        let mut line = [0u8; 128];
        crate::utils::scan_dir_while(c"/sys/fs/btrfs", |name, dirfd| {
            if let Some(n) = crate::utils::read_line_at(dirfd, name, b"/label", &mut line)
                && n > 0
            {
                vars.insert(
                    "label".into(),
                    String::from_utf8_lossy(&line[..n]).into_owned(),
                );
            }
            if let Some(n) = crate::utils::read_line_at(dirfd, name, b"/nodesize", &mut line) {
                vars.insert(
                    "nodesize".into(),
                    String::from_utf8_lossy(&line[..n]).into_owned(),
                );
            }
            if let Some(n) = crate::utils::read_line_at(dirfd, name, b"/sectorsize", &mut line) {
                vars.insert(
                    "sectorsize".into(),
                    String::from_utf8_lossy(&line[..n]).into_owned(),
                );
            }
            false
        });
        let display = format!("{} / {} ({:.0}%) on {}", used_fmt, total_fmt, pct, mount);
        return Some((display, vars));
    }
    None
}
