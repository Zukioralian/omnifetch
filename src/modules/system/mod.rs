pub mod bios;
pub mod board;
pub mod bootmgr;
pub mod chassis;
pub mod datetime;
pub mod host;
pub mod initsystem;
pub mod kernel;
pub mod loadavg;
pub mod locale;
pub mod os;
pub mod packages;
pub mod processes;
pub mod security;
pub mod tpm;
pub mod uptime;
pub mod users;
pub mod version;

/// Placeholder check for the trimmed
/// raw value, so placeholder values are rejected before allocating
/// the lossy String. Placeholder strings are pure ASCII; a lossy
/// conversion can only produce one from the identical ASCII bytes,
/// so checking the raw bytes first is exact.
fn is_smbios_value_set_bytes(raw: &[u8]) -> bool {
    let start = raw
        .iter()
        .position(|&b| b != 0 && !b.is_ascii_whitespace())
        .unwrap_or(raw.len());
    let stop = raw
        .iter()
        .rposition(|&b| b != 0 && !b.is_ascii_whitespace())
        .map_or(start, |i| i + 1);
    let s = &raw[start..stop];
    if s.is_empty() {
        return false;
    }
    if s.starts_with(b"to be filled") || s.starts_with(b"to be set") || s.starts_with(b"0x0000") {
        return false;
    }
    ![
        b"oem".as_slice(),
        b"o.e.m.",
        b"system product",
        b"system product name",
        b"unknown product",
        b"none",
        b"system name",
        b"system version",
        b"system sku#",
        b"default string",
        b"undefined",
        b"not specified",
        b"not applicable",
        b"not defined",
        b"not available",
        b"invalid",
        b"type1productconfigid",
        b"tbd by oem",
        b"no enclosure",
        b"chassis version",
        b"all series",
        b"n/a",
        b"unknown",
        b"standard",
    ]
    .iter()
    .any(|placeholder| s.eq_ignore_ascii_case(placeholder))
}

pub(crate) fn read_smbios_value(attr: &str) -> Option<String> {
    // host/board/bios/chassis together read ~15 DMI attributes; keep the
    // two candidate directories open for the process and resolve each
    // attribute with a single relative openat instead of formatting two
    // absolute paths per attribute. The two paths usually resolve to
    // the same directory (/sys/class/dmi/id symlinks to
    // /sys/devices/virtual/dmi/id); deduplicate by (dev, ino) so a
    // missing attribute is not probed twice in the same directory.
    static DIRS: std::sync::OnceLock<[i32; 2]> = std::sync::OnceLock::new();
    let dirs = DIRS.get_or_init(|| {
        let open_dir = |path: &std::ffi::CStr| unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        let primary = open_dir(c"/sys/devices/virtual/dmi/id");
        let mut fallback = open_dir(c"/sys/class/dmi/id");
        if primary >= 0 && fallback >= 0 {
            let mut st_primary: libc::stat = unsafe { std::mem::zeroed() };
            let mut st_fallback: libc::stat = unsafe { std::mem::zeroed() };
            let same = unsafe {
                libc::fstat(primary, &mut st_primary) == 0
                    && libc::fstat(fallback, &mut st_fallback) == 0
                    && st_primary.st_dev == st_fallback.st_dev
                    && st_primary.st_ino == st_fallback.st_ino
            };
            if same {
                unsafe { libc::close(fallback) };
                fallback = -1;
            }
        }
        [primary, fallback]
    });
    let mut buf = [0u8; 512];
    for &dirfd in dirs {
        if dirfd < 0 {
            continue;
        }
        if let Some(n) = crate::utils::read_line_at(dirfd, attr.as_bytes(), b"", &mut buf) {
            let raw = &buf[..n];
            if !is_smbios_value_set_bytes(raw) {
                // A placeholder in the primary location must not mask a real
                // value in the fallback location (previous behavior filtered
                // after choosing, so placeholders hid the fallback; keep the
                // fallback reachable only when the primary read failed).
                return None;
            }
            let start = raw
                .iter()
                .position(|&b| b != 0 && !b.is_ascii_whitespace())
                .unwrap_or(raw.len());
            let stop = raw
                .iter()
                .rposition(|&b| b != 0 && !b.is_ascii_whitespace())
                .map_or(start, |i| i + 1);
            return Some(String::from_utf8_lossy(&raw[start..stop]).into_owned());
        }
    }
    None
}
