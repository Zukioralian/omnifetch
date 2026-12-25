use crate::utils;
use std::borrow::Cow;
use std::collections::HashMap;

/// Device-selection options for `disk` (config `disk_folders`,
/// `disk_show_removable`, `disk_show_btrfs_subvolumes`). The default
/// is exactly the historical behaviour: every mount that passes the
/// built-in filters, removable media included, one row per device
/// (so btrfs subvolumes of one filesystem collapse to the first).
#[derive(Clone, Copy)]
pub struct DiskOptions<'a> {
    /// Explicit mountpoints; empty means automatic selection. A
    /// listed mountpoint is shown even if the automatic filters
    /// would hide it (pseudo-filesystem, snap, `/boot/efi`, a second
    /// subvolume of one device, removable media): naming it in the
    /// config is the request. Rows follow the list order.
    pub folders: &'a [String],
    pub show_removable: bool,
    pub show_btrfs_subvolumes: bool,
    /// Compute `{create_time}` / `{age_days}` (one `statx` on `/`).
    /// Only set when a `[format] disk` template references them, so
    /// the default run pays no extra syscall for the OS-age recipe.
    pub age_vars: bool,
}

impl Default for DiskOptions<'_> {
    fn default() -> Self {
        Self {
            folders: &[],
            show_removable: true,
            show_btrfs_subvolumes: false,
            age_vars: false,
        }
    }
}

fn is_pseudo_fs(fstype: &str) -> bool {
    // Ordered by how often these appear in a typical /proc/mounts so the
    // common cases hit after a few comparisons.
    matches!(
        fstype,
        "tmpfs"
            | "proc"
            | "sysfs"
            | "cgroup2"
            | "overlay"
            | "devtmpfs"
            | "devpts"
            | "cgroup"
            | "mqueue"
            | "hugetlbfs"
            | "securityfs"
            | "debugfs"
            | "tracefs"
            | "configfs"
            | "fusectl"
            | "pstore"
            | "bpf"
            | "efivarfs"
            | "autofs"
            | "squashfs"
            | "rpc_pipefs"
            | "nfsd"
            | "binfmt_misc"
            | "nsfs"
            | "ramfs"
    )
}

fn unescape_mount(s: &str) -> Cow<'_, str> {
    if !s.contains('\\') {
        return Cow::Borrowed(s);
    }
    Cow::Owned(
        s.replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\012", "\n")
            .replace("\\134", "\\"),
    )
}

/// Index of `mount` in the explicit folder list, if listed.
fn folder_index(folders: &[String], mount: &str) -> Option<usize> {
    folders.iter().position(|folder| folder == mount)
}

/// The `subvol=` mount option of a btrfs mount, if present.
fn subvol_of(opts: &str) -> Option<&str> {
    opts.split(',').find_map(|opt| opt.strip_prefix("subvol="))
}

/// Whole-disk name under `/sys/block` for a partition device node:
/// `/dev/sda1` -> `sda`, `/dev/nvme0n1p2` -> `nvme0n1`,
/// `/dev/mmcblk0p1` -> `mmcblk0`, `/dev/vda` -> `vda`. Anything we
/// cannot map confidently (device-mapper, `/dev/disk/by-*`, network
/// filesystems) yields `None`, and unknown is never treated as
/// removable: hiding a disk we failed to classify would be worse
/// than showing a removable one.
fn block_base_name(dev: &str) -> Option<&str> {
    let name = dev.strip_prefix("/dev/")?;
    if name.is_empty() || name.contains('/') {
        return None;
    }
    // nvme0n1p2 / mmcblk0p1 / loop0p1: partition suffix is `p<digits>`
    // after a name that itself ends in a digit.
    if let Some(p) = name.rfind('p') {
        let (base, part) = name.split_at(p);
        if !base.is_empty()
            && base.ends_with(|c: char| c.is_ascii_digit())
            && part.len() > 1
            && part[1..].bytes().all(|b| b.is_ascii_digit())
        {
            return Some(base);
        }
    }
    // Whole-disk names that end in a digit themselves.
    if ["nvme", "mmcblk", "loop"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        && name.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Some(name);
    }
    // sda1 / vda2 / xvda3: trailing partition digits after the
    // drive letters of the classic sd/vd/xvd/hd naming.
    for prefix in ["xvd", "sd", "vd", "hd", "sr"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            let letters = rest.trim_end_matches(|c: char| c.is_ascii_digit());
            if !letters.is_empty() && letters.bytes().all(|b| b.is_ascii_alphabetic()) {
                return Some(&name[..prefix.len() + letters.len()]);
            }
        }
    }
    None
}

/// Whether the device behind a mount is removable media, per
/// `/sys/block/<disk>/removable`. Only consulted when
/// `disk_show_removable = false`; unclassifiable devices count as
/// fixed (see `block_base_name`).
fn is_removable(dev: &str, cache: &mut Vec<(String, bool)>) -> bool {
    let Some(base) = block_base_name(dev) else {
        return false;
    };
    if let Some((_, removable)) = cache.iter().find(|(seen, _)| seen == base) {
        return *removable;
    }
    let removable = utils::read_first_line(format!("/sys/block/{base}/removable"))
        .is_some_and(|value| value == "1");
    cache.push((base.to_string(), removable));
    removable
}

/// Birth time of `/` in Unix seconds via `statx(STATX_BTIME)`: the
/// filesystem creation time of the root directory, the usual proxy
/// for "when was this OS installed". `None` when the filesystem
/// does not report a birth time (mask bit clear or `btime == 0`,
/// e.g. some tmpfs/overlay setups) — the caller then leaves the
/// variables honestly empty instead of inventing a date.
fn root_birth_time() -> Option<i64> {
    let mut stx: libc::statx = unsafe { std::mem::zeroed() };
    let rc = unsafe {
        libc::statx(
            libc::AT_FDCWD,
            c"/".as_ptr(),
            0,
            libc::STATX_BTIME,
            &mut stx,
        )
    };
    if rc != 0 || stx.stx_mask & libc::STATX_BTIME == 0 || stx.stx_btime.tv_sec <= 0 {
        return None;
    }
    Some(stx.stx_btime.tv_sec)
}

/// Whole days between a birth time and now; a birth time in the
/// future (clock skew at install time) clamps to 0, never negative.
fn age_days(birth_secs: i64, now_secs: i64) -> u64 {
    if now_secs <= birth_secs {
        0
    } else {
        ((now_secs - birth_secs) / 86_400) as u64
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` (ISO 8601, UTC) for a Unix timestamp.
/// Pure civil-date arithmetic (Howard Hinnant's algorithm), so it
/// needs no `localtime`/`strftime` and is unit-testable.
fn format_iso_utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (hour, minute, second) = (tod / 3600, (tod % 3600) / 60, tod % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

struct Entry {
    /// Position in `disk_folders` (`usize::MAX` in automatic mode,
    /// where mount order is kept as before).
    order: usize,
    mount: String,
    display: String,
    used_fmt: String,
    total_fmt: String,
    pct: u64,
}

#[allow(dead_code)] // default-options entry point (AGENTS.md module contract)
pub fn collect() -> Option<(String, HashMap<String, String>)> {
    collect_with_options(DiskOptions::default())
}

pub fn collect_with_options(options: DiskOptions<'_>) -> Option<(String, HashMap<String, String>)> {
    // Shared /proc/mounts snapshot with btrfs.
    let mounts_str: &str = std::str::from_utf8(crate::utils::mounts_bytes()?).ok()?;
    // Only a handful of mounts pass the filters; linear Vec scans beat
    // SipHash HashSets at this size.
    let mut seen_devices: Vec<&str> = Vec::new();
    let mut seen_subvols: Vec<(&str, &str)> = Vec::new();
    let mut seen_mounts: Vec<Cow<'_, str>> = Vec::new();
    let mut removable_cache: Vec<(String, bool)> = Vec::new();
    let mut entries: Vec<Entry> = Vec::new();

    for line in mounts_str.lines() {
        // Kernel separates the first fields with single spaces and escapes
        // spaces inside paths as \040, so a plain byte split is exact and
        // avoids split_whitespace's Unicode checks on every character.
        let mut parts = line.split(' ');
        let dev = match parts.next() {
            Some(d) if !d.is_empty() => d,
            _ => continue,
        };
        let mount_raw = match parts.next() {
            Some(m) => m,
            None => continue,
        };
        let fstype = match parts.next() {
            Some(f) => f,
            None => continue,
        };
        let opts = parts.next().unwrap_or("");

        let mount = unescape_mount(mount_raw);
        // An explicitly listed folder bypasses the automatic
        // filters below; everything else keeps them byte-for-byte.
        let listed = folder_index(options.folders, &mount);
        if !options.folders.is_empty() && listed.is_none() {
            continue;
        }
        if listed.is_none() {
            if is_pseudo_fs(fstype) || opts.contains("x-gvfs-hide") {
                continue;
            }
            if dev.starts_with("/dev/loop")
                || dev.starts_with("/dev/ram")
                || dev.starts_with("/dev/fd")
            {
                continue;
            }
            if mount.starts_with("/snap/")
                || mount.starts_with("/var/lib/snapd")
                || mount.starts_with("/bedrock/strata/")
                || mount == "/boot/efi"
            {
                continue;
            }
            if !dev.starts_with('/') && fstype != "zfs" && fstype != "9p" {
                continue;
            }
            if !options.show_removable && is_removable(dev, &mut removable_cache) {
                continue;
            }
        }
        if seen_mounts.contains(&mount) {
            continue;
        }
        if seen_devices.contains(&dev) && listed.is_none() {
            // One row per device by default, which is what collapses
            // btrfs subvolumes (same device, different `subvol=`)
            // and bind mounts. Opting into subvolumes keeps each
            // distinct subvolume of a btrfs filesystem.
            let distinct_subvol = options.show_btrfs_subvolumes
                && fstype == "btrfs"
                && subvol_of(opts).is_some_and(|subvol| !seen_subvols.contains(&(dev, subvol)));
            if !distinct_subvol {
                continue;
            }
        }
        seen_devices.push(dev);
        if let Some(subvol) = subvol_of(opts) {
            seen_subvols.push((dev, subvol));
        }
        seen_mounts.push(mount.clone());

        let mount_bytes = mount.as_bytes();
        if mount_bytes.len() >= 4096 || mount_bytes.contains(&0) {
            continue;
        }
        let mut c_mount = [0u8; 4096];
        c_mount[..mount_bytes.len()].copy_from_slice(mount_bytes);
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { crate::utils::raw_sys::sys_statfs(c_mount.as_ptr(), &mut st) } != 0 {
            continue;
        }
        let frsize = if st.f_frsize > 0 {
            st.f_frsize as u64
        } else {
            st.f_bsize as u64
        };
        let total = st.f_blocks as u64 * frsize;
        if total == 0 {
            continue;
        }
        let free = st.f_bavail as u64 * frsize;
        let used = total.saturating_sub(free);
        let pct = ((used as f64 / total as f64) * 100.0).round() as u64;

        let mut used_fmt = String::with_capacity(16);
        let mut total_fmt = String::with_capacity(16);
        utils::format_bytes_into(&mut used_fmt, used);
        utils::format_bytes_into(&mut total_fmt, total);
        let mut display =
            String::with_capacity(mount.len() + used_fmt.len() + total_fmt.len() + 16);
        display.push_str(&mount);
        display.push_str(": ");
        display.push_str(&used_fmt);
        display.push_str(" / ");
        display.push_str(&total_fmt);
        display.push_str(" (");
        let mut pct_buf = [0u8; 24];
        display.push_str(utils::u64_to_ascii(pct, &mut pct_buf));
        display.push_str("%)");
        entries.push(Entry {
            order: listed.unwrap_or(usize::MAX),
            mount: mount.into_owned(),
            display,
            used_fmt,
            total_fmt,
            pct,
        });
    }

    if entries.is_empty() {
        return None;
    }
    if !options.folders.is_empty() {
        // Stable: rows follow the config list order.
        entries.sort_by_key(|entry| entry.order);
    }

    // Template variables describe `/` when it is shown, else the
    // first row — the historical choice.
    let primary = entries
        .iter()
        .find(|entry| entry.mount == "/")
        .unwrap_or(&entries[0]);
    if !crate::modules::collect_needs_vars() && !options.age_vars {
        let displays: Vec<&str> = entries.iter().map(|entry| entry.display.as_str()).collect();
        return Some((displays.join(", "), HashMap::new()));
    }
    let mut vars = disk_vars(primary);

    if options.age_vars {
        // OS-install age from the root directory's birth time. The
        // variables are always present when requested (empty when
        // the filesystem reports no birth time) so a template
        // renders an honest blank instead of a literal `{age_days}`.
        match root_birth_time() {
            Some(birth) => {
                let now = unsafe { libc::time(std::ptr::null_mut()) };
                vars.insert("create_time".into(), format_iso_utc(birth));
                vars.insert("age_days".into(), age_days(birth, now).to_string());
            }
            None => {
                vars.insert("create_time".into(), String::new());
                vars.insert("age_days".into(), String::new());
            }
        }
    }

    let displays: Vec<&str> = entries.iter().map(|entry| entry.display.as_str()).collect();
    Some((displays.join(", "), vars))
}

fn disk_vars(primary: &Entry) -> HashMap<String, String> {
    let mut vars = HashMap::with_capacity(10);
    vars.insert("m".into(), primary.mount.clone());
    vars.insert("mount".into(), primary.mount.clone());
    vars.insert("u".into(), primary.used_fmt.clone());
    vars.insert("used".into(), primary.used_fmt.clone());
    vars.insert("t".into(), primary.total_fmt.clone());
    vars.insert("total".into(), primary.total_fmt.clone());
    let pct_s = primary.pct.to_string();
    vars.insert("p".into(), pct_s.clone());
    vars.insert("pct".into(), pct_s);
    vars
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_matching_is_exact() {
        let folders = vec!["/".to_string(), "/home".to_string()];
        assert_eq!(folder_index(&folders, "/"), Some(0));
        assert_eq!(folder_index(&folders, "/home"), Some(1));
        assert_eq!(folder_index(&folders, "/home/user"), None);
        assert_eq!(folder_index(&[], "/"), None);
    }

    #[test]
    fn block_base_names() {
        assert_eq!(block_base_name("/dev/sda1"), Some("sda"));
        assert_eq!(block_base_name("/dev/sdb"), Some("sdb"));
        assert_eq!(block_base_name("/dev/vda2"), Some("vda"));
        assert_eq!(block_base_name("/dev/nvme0n1p2"), Some("nvme0n1"));
        assert_eq!(block_base_name("/dev/nvme0n1"), Some("nvme0n1"));
        assert_eq!(block_base_name("/dev/mmcblk0p1"), Some("mmcblk0"));
        // Unclassifiable: never guessed, never hidden as removable.
        assert_eq!(block_base_name("/dev/mapper/vg-root"), None);
        assert_eq!(block_base_name("/dev/dm-0"), None);
        assert_eq!(block_base_name("tmpfs"), None);
        assert_eq!(block_base_name("/dev/"), None);
    }

    #[test]
    fn subvol_option_parsing() {
        assert_eq!(
            subvol_of("rw,relatime,compress=zstd,subvol=/@home"),
            Some("/@home")
        );
        assert_eq!(subvol_of("rw,subvolid=256,subvol=/@"), Some("/@"));
        assert_eq!(subvol_of("rw,relatime"), None);
    }

    #[test]
    fn iso_utc_and_age_arithmetic() {
        assert_eq!(format_iso_utc(0), "1970-01-01T00:00:00Z");
        // 2024-02-29T12:34:56Z, a leap day.
        assert_eq!(format_iso_utc(1_709_210_096), "2024-02-29T12:34:56Z");
        // 2026-12-13T00:00:00Z.
        assert_eq!(format_iso_utc(1_797_120_000), "2026-12-13T00:00:00Z");
        assert_eq!(age_days(0, 86_400 * 10 + 3_600), 10);
        assert_eq!(age_days(86_400, 86_400), 0);
        assert_eq!(age_days(200_000, 100_000), 0, "future birth clamps");
    }
}
