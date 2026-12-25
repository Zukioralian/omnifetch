use std::collections::HashMap;
use std::fs;
use std::fs::File;
use std::io::Read;

// Fast path for markers whose two anchors are the same byte ("ll" in
// "installed"). One 16-byte compare yields both lanes: `mask & (mask >> 1)`
// selects starts where byte i and i+1 are the anchor, so we load each chunk
// once instead of once per anchor.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn scan_same_adjacent_avx2<const N: usize>(
    bytes: &[u8],
    needle: &[u8; N],
    anchor: usize,
    count: &mut usize,
) -> usize {
    use core::arch::x86_64::*;
    let starts = bytes.len().saturating_sub(N - 1);
    let mut next = 0usize;
    let key = _mm256_set1_epi8(needle[anchor] as i8);
    while next + anchor + 32 <= bytes.len() && next < starts {
        let base = next;
        let p = unsafe { bytes.as_ptr().add(base + anchor) };
        let mask = unsafe {
            let c = _mm256_loadu_si256(p as *const __m256i);
            _mm256_movemask_epi8(_mm256_cmpeq_epi8(c, key)) as u32
        };
        let mut hits = mask & (mask >> 1);
        let limit = (starts - base).min(31);
        if limit < 31 {
            hits &= (1u32 << limit) - 1;
        }
        next = base + 31;
        while hits != 0 {
            let i = base + hits.trailing_zeros() as usize;
            hits &= hits - 1;
            if bytes[i..].starts_with(needle) {
                *count += 1;
                let end = i + N;
                if end > next {
                    next = end;
                    break;
                }
                hits &= u32::MAX << (end - base);
            }
        }
    }
    while next < starts {
        if bytes[next..].starts_with(needle) {
            *count += 1;
            next += N;
        } else {
            next += 1;
        }
    }
    next
}

#[cfg(target_arch = "x86_64")]
fn scan_same_adjacent<const N: usize>(
    bytes: &[u8],
    needle: &[u8; N],
    anchor: usize,
    count: &mut usize,
    avx2: bool,
) -> usize {
    if avx2 {
        return unsafe { scan_same_adjacent_avx2(bytes, needle, anchor, count) };
    }
    use core::arch::x86_64::*;

    let starts = bytes.len().saturating_sub(N - 1);
    let mut next = 0usize;
    #[cfg(target_feature = "avx2")]
    let key = unsafe { _mm256_set1_epi8(needle[anchor] as i8) };
    #[cfg(not(target_feature = "avx2"))]
    let key = unsafe { _mm_set1_epi8(needle[anchor] as i8) };

    while next + anchor + 32 <= bytes.len() && next < starts {
        let base = next;
        let p = unsafe { bytes.as_ptr().add(base + anchor) };
        #[cfg(target_feature = "avx2")]
        let mask = unsafe {
            let c = _mm256_loadu_si256(p as *const __m256i);
            _mm256_movemask_epi8(_mm256_cmpeq_epi8(c, key)) as u32
        };
        #[cfg(not(target_feature = "avx2"))]
        let mask = unsafe {
            let c0 = _mm_loadu_si128(p as *const __m128i);
            let c1 = _mm_loadu_si128(p.add(16) as *const __m128i);
            (_mm_movemask_epi8(_mm_cmpeq_epi8(c0, key)) as u32)
                | ((_mm_movemask_epi8(_mm_cmpeq_epi8(c1, key)) as u32) << 16)
        };
        // Bit 31 has no following byte in this chunk, so it is naturally
        // dropped; the next iteration starts at +31 and covers it.
        let mut hits = mask & (mask >> 1);
        let limit = (starts - base).min(31);
        if limit < 31 {
            hits &= (1u32 << limit) - 1;
        }
        next = base + 31;
        while hits != 0 {
            let i = base + hits.trailing_zeros() as usize;
            hits &= hits - 1;
            if bytes[i..].starts_with(needle) {
                *count += 1;
                let end = i + N;
                if end > next {
                    next = end;
                    break;
                }
                hits &= u32::MAX << (end - base);
            }
        }
    }

    while next < starts {
        if bytes[next..].starts_with(needle) {
            *count += 1;
            next += N;
        } else {
            next += 1;
        }
    }
    next
}

// Return the next start position to examine, including when a match consumes
// part of the suffix that must otherwise carry over to the next read.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn scan_avx2<const N: usize>(
    bytes: &[u8],
    needle: &[u8; N],
    anchors: [usize; 2],
    count: &mut usize,
) -> usize {
    use core::arch::x86_64::*;
    let [a, b] = anchors;
    let starts = bytes.len().saturating_sub(N - 1);
    let mut next = 0usize;
    let key_a = _mm256_set1_epi8(needle[a] as i8);
    let key_b = _mm256_set1_epi8(needle[b] as i8);
    while starts - next >= 32 {
        let base = next;
        let mask = unsafe {
            let left = _mm256_loadu_si256(bytes.as_ptr().add(base + a) as *const __m256i);
            let right = _mm256_loadu_si256(bytes.as_ptr().add(base + b) as *const __m256i);
            _mm256_movemask_epi8(_mm256_and_si256(
                _mm256_cmpeq_epi8(left, key_a),
                _mm256_cmpeq_epi8(right, key_b),
            )) as u32
        };
        next = base + 32;
        let mut mask = mask;
        while mask != 0 {
            let i = base + mask.trailing_zeros() as usize;
            mask &= mask - 1;
            if bytes[i..].starts_with(needle) {
                *count += 1;
                let end = i + N;
                if end >= next {
                    next = end;
                    break;
                }
                mask &= u32::MAX << (end - base);
            }
        }
        if next >= starts {
            return next;
        }
    }
    while next < starts {
        if bytes[next..].starts_with(needle) {
            *count += 1;
            next += N;
        } else {
            next += 1;
        }
    }
    next
}

fn scan<const N: usize>(
    bytes: &[u8],
    needle: &[u8; N],
    _anchors: [usize; 2],
    count: &mut usize,
    avx2: bool,
) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        let [a, b] = _anchors;
        if b == a + 1 && needle[a] == needle[b] {
            return scan_same_adjacent(bytes, needle, a, count, avx2);
        }
        if avx2 {
            return unsafe { scan_avx2(bytes, needle, _anchors, count) };
        }
    }

    let starts = bytes.len().saturating_sub(N - 1);
    let mut next = 0;

    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::_mm_set1_epi8;
        // SSE2 is baseline on x86-64. Check 32 starts with two adjacent
        // 16-lane checks; the last complete marker bounds both loads.
        let [a, b] = _anchors;
        let (key_a, key_b) = unsafe {
            (
                _mm_set1_epi8(needle[a] as i8),
                _mm_set1_epi8(needle[b] as i8),
            )
        };
        while starts - next >= 32 {
            let mut mask: u32;
            unsafe {
                core::arch::asm!(
                    "movdqu {left}, [{ptr_a}]",
                    "movdqu {right}, [{ptr_b}]",
                    "pcmpeqb {left}, {key_a}",
                    "pcmpeqb {right}, {key_b}",
                    "pand {left}, {right}",
                    "pmovmskb {mask:e}, {left}",
                    "movdqu {left}, [{ptr_a} + 16]",
                    "movdqu {right}, [{ptr_b} + 16]",
                    "pcmpeqb {left}, {key_a}",
                    "pcmpeqb {right}, {key_b}",
                    "pand {left}, {right}",
                    "pmovmskb {high:e}, {left}",
                    "shl {high:e}, 16",
                    "or {mask:e}, {high:e}",
                    ptr_a = in(reg) bytes.as_ptr().add(next + a),
                    ptr_b = in(reg) bytes.as_ptr().add(next + b),
                    key_a = in(xmm_reg) key_a,
                    key_b = in(xmm_reg) key_b,
                    left = out(xmm_reg) _,
                    right = out(xmm_reg) _,
                    mask = out(reg) mask,
                    high = out(reg) _,
                    options(pure, readonly, nostack)
                );
            }
            let base = next;
            next += 32;
            while mask != 0 {
                let i = base + mask.trailing_zeros() as usize;
                mask &= mask - 1;
                if bytes[i..].starts_with(needle) {
                    *count += 1;
                    let end = i + N;
                    if end >= next {
                        next = end;
                        break;
                    }
                    mask &= u32::MAX << (end - base);
                }
            }
            if next >= starts {
                return next;
            }
        }
    }

    while next < starts {
        if bytes[next..].starts_with(needle) {
            *count += 1;
            next += N;
        } else {
            next += 1;
        }
    }
    next
}

fn count_records<const N: usize>(
    mut reader: impl Read,
    needle: &[u8; N],
    anchors: [usize; 2],
) -> usize {
    // Detect AVX2 once per file instead of once per 64 KiB chunk.
    #[cfg(target_arch = "x86_64")]
    let avx2 = is_x86_feature_detected!("avx2");
    #[cfg(not(target_arch = "x86_64"))]
    let avx2 = false;
    const BUF_LEN: usize = 64 * 1024;
    let mut raw = std::mem::MaybeUninit::<[u8; BUF_LEN]>::uninit();
    let buf = unsafe { std::slice::from_raw_parts_mut(raw.as_mut_ptr() as *mut u8, BUF_LEN) };
    let mut carry = 0;
    let mut count = 0;
    loop {
        match reader.read(&mut buf[carry..]) {
            Ok(0) => break,
            Ok(n) => {
                let valid = carry + n;
                let consumed = scan(&buf[..valid], needle, anchors, &mut count, avx2);
                carry = valid - consumed;
                buf.copy_within(consumed..valid, 0);
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    count
}

fn count_records_path<const N: usize>(path: &str, needle: &[u8; N], anchors: [usize; 2]) -> usize {
    File::open(path)
        .map(|f| count_records(f, needle, anchors))
        .unwrap_or(0)
}

/// Count subdirectories of an open directory fd via getdents64
/// `d_type` (DT_UNKNOWN falls back to fstatat without following
/// links, matching `DirEntry::file_type().is_dir()`).
fn count_dirs_fd(dirfd: i32) -> usize {
    let mut count = 0usize;
    crate::utils::scan_dir_fd_typed_while(dirfd, |name, fd, d_type| {
        if crate::utils::entry_is_dir(fd, name, d_type) {
            count += 1;
        }
        true
    });
    count
}

fn count_dirs(path: &[u8]) -> usize {
    match crate::utils::open_dir_bytes(path) {
        Some(fd) => {
            let count = count_dirs_fd(fd);
            crate::utils::close_fd(fd);
            count
        }
        None => 0,
    }
}

/// Flatpak counting with a dirfd chain (base -> app|runtime -> id ->
/// arch -> branch) instead of PathBuf joins at every level. Counting
/// semantics are unchanged: an id counts once when some arch/branch
/// has an `active` entry; `.Locale`/`.Debug`/`.Sources`/`.Docs`
/// ids are skipped, as are non-directories at the id and arch levels.
fn count_flatpak_dir(base_fd: i32) -> usize {
    let mut total = 0;
    for kind in [b"app".as_slice(), b"runtime"] {
        crate::utils::scan_dir_at_typed(base_fd, kind, |entry, kind_fd, d_type| {
            if entry.ends_with(b".Locale")
                || entry.ends_with(b".Debug")
                || entry.ends_with(b".Sources")
                || entry.ends_with(b".Docs")
            {
                return;
            }
            if !crate::utils::entry_is_dir(kind_fd, entry, d_type) {
                return;
            }
            let mut found = false;
            crate::utils::scan_dir_at_typed_while(kind_fd, entry, |arch, entry_fd, arch_type| {
                if !crate::utils::entry_is_dir(entry_fd, arch, arch_type) {
                    return true;
                }
                crate::utils::scan_dir_at_while(entry_fd, arch, |branch, arch_fd| {
                    // branch/active existence (follows links, as
                    // Path::exists did); branch itself is not
                    // type-checked, as before.
                    let mut rel = [0u8; 512];
                    let rel_len = branch.len() + 7;
                    let exists = if rel_len < rel.len() {
                        rel[..branch.len()].copy_from_slice(branch);
                        rel[branch.len()..rel_len].copy_from_slice(b"/active");
                        crate::utils::exists_at(arch_fd, &rel[..rel_len], b"")
                    } else {
                        let mut v = branch.to_vec();
                        v.extend_from_slice(b"/active");
                        crate::utils::exists_at(arch_fd, &v, b"")
                    };
                    if exists {
                        found = true;
                        return false;
                    }
                    true
                });
                !found
            });
            if found {
                total += 1;
            }
        });
    }
    total
}

fn count_flatpak_at(base: &[u8]) -> usize {
    match crate::utils::open_dir_bytes(base) {
        Some(fd) => {
            let count = count_flatpak_dir(fd);
            crate::utils::close_fd(fd);
            count
        }
        None => 0,
    }
}

/// Byte scan for `DBPath` in pacman.conf content. Mirrors the old
/// line-based parse: trimmed lines, `#` comments skipped, first
/// `DBPath = <value>` with a non-empty value wins.
fn pacman_db_path_from_conf(conf: &[u8]) -> Option<Vec<u8>> {
    for raw_line in conf.split(|&b| b == b'\n') {
        let line = trim_ascii(raw_line);
        if line.starts_with(b"#") {
            continue;
        }
        if let Some(rest) = line.strip_prefix(b"DBPath")
            && let Some(eq) = rest.iter().position(|&b| b == b'=')
        {
            let val = trim_ascii(&rest[eq + 1..]);
            if !val.is_empty() {
                // PathBuf::from(val).join("local")
                let mut path = val.to_vec();
                if !path.ends_with(b"/") {
                    path.push(b'/');
                }
                path.extend_from_slice(b"local");
                return Some(path);
            }
        }
    }
    None
}

fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let stop = bytes
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |i| i + 1);
    &bytes[start..stop]
}

fn pacman_db_path() -> Vec<u8> {
    // Stack buffer first; heap fallback only for oversized configs.
    // Invalid UTF-8 keeps the old read_to_string failure semantics
    // (fall through to the default path).
    let mut buf = [0u8; 8192];
    let parsed = match crate::utils::read_file_bytes(b"/etc/pacman.conf", &mut buf) {
        Some(n) if n < buf.len() => {
            if std::str::from_utf8(&buf[..n]).is_ok() {
                pacman_db_path_from_conf(&buf[..n])
            } else {
                None
            }
        }
        Some(_) => fs::read_to_string("/etc/pacman.conf")
            .ok()
            .and_then(|conf| pacman_db_path_from_conf(conf.as_bytes())),
        None => None,
    };
    parsed.unwrap_or_else(|| b"/var/lib/pacman/local".to_vec())
}

fn append_count(display: &mut String, count: usize, manager: &str) {
    use std::fmt::Write;

    if !display.is_empty() {
        display.push_str(", ");
    }
    write!(display, "{count} ({manager})").unwrap();
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut display = String::new();
    // xbps (Void Linux)
    crate::utils::scan_dir_while(c"/var/db/xbps", |name, dirfd| {
        if name.starts_with(b"pkgdb-") && name.ends_with(b".plist") {
            let mut path = [0u8; 256];
            if name.len() < path.len() {
                path[..name.len()].copy_from_slice(name);
                let fd = unsafe {
                    libc::openat(
                        dirfd,
                        path.as_ptr() as *const libc::c_char,
                        libc::O_RDONLY | libc::O_CLOEXEC,
                    )
                };
                if fd >= 0 {
                    use std::os::unix::io::FromRawFd as _;
                    let f = unsafe { File::from_raw_fd(fd) };
                    // Anchor on the rare "ll" in "installed": anchoring on the
                    // leading "in" also matches every `<string>` opening tag,
                    // which floods the verifier with false positives.
                    let cnt = count_records(f, b"<string>installed</string>", [13, 14]);
                    if cnt > 0 {
                        append_count(&mut display, cnt, "xbps");
                    }
                }
            }
            return false;
        }
        true
    });

    // pacman
    let pacman_cnt = count_dirs(&pacman_db_path());
    if pacman_cnt > 0 {
        append_count(&mut display, pacman_cnt, "pacman");
    }

    // dpkg
    let dpkg_cnt = count_records_path(
        "/var/lib/dpkg/status",
        b"\nStatus: install ok installed",
        [0, 1],
    );
    if dpkg_cnt > 0 {
        append_count(&mut display, dpkg_cnt, "dpkg");
    }

    let mut flatpak_cnt = count_flatpak_at(b"/var/lib/flatpak");
    // HOME via getenv bytes; invalid UTF-8 skips the user dir, as
    // env::var did. The dirfd chain avoids PathBuf joins.
    if let Some(home) = crate::utils::env_bytes(c"HOME")
        && !home.is_empty()
        && std::str::from_utf8(home).is_ok()
        && let Some(home_fd) = crate::utils::open_dir_bytes(home)
    {
        if let Some(fd) = crate::utils::open_dir_at(home_fd, b".local/share/flatpak") {
            flatpak_cnt += count_flatpak_dir(fd);
            crate::utils::close_fd(fd);
        }
        crate::utils::close_fd(home_fd);
    }
    if flatpak_cnt > 0 {
        append_count(&mut display, flatpak_cnt, "flatpak");
    }
    // snap
    let snap_dir: Option<&[u8]> = if crate::utils::is_dir_bytes(b"/snap") {
        Some(b"/snap")
    } else if crate::utils::is_dir_bytes(b"/var/lib/snapd/snap") {
        Some(b"/var/lib/snapd/snap")
    } else {
        None
    };
    if let Some(dir) = snap_dir {
        let mut cnt = 0usize;
        crate::utils::scan_dir_bytes_typed_while(dir, |name, dirfd, d_type| {
            if name != b"bin" && crate::utils::entry_is_dir(dirfd, name, d_type) {
                cnt += 1;
            }
            true
        });
        if cnt > 0 {
            append_count(&mut display, cnt, "snap");
        }
    }

    // apk (Alpine)
    let apk_cnt = count_records_path("/lib/apk/db/installed", b"\nP:", [0, 1]);
    if apk_cnt > 0 {
        append_count(&mut display, apk_cnt, "apk");
    }

    // emerge (Gentoo)
    {
        let mut cnt = 0usize;
        crate::utils::scan_dir_typed(c"/var/db/pkg", |name, dirfd, d_type| {
            if crate::utils::entry_is_dir(dirfd, name, d_type)
                && let Some(cat_fd) = crate::utils::open_dir_at(dirfd, name)
            {
                cnt += count_dirs_fd(cat_fd);
                crate::utils::close_fd(cat_fd);
            }
        });
        if cnt > 0 {
            append_count(&mut display, cnt, "emerge");
        }
    }

    // eopkg (Solus)
    let eopkg_cnt = count_dirs(b"/var/lib/eopkg/package");
    if eopkg_cnt > 0 {
        append_count(&mut display, eopkg_cnt, "eopkg");
    }

    if display.is_empty() {
        None
    } else {
        let mut vars = HashMap::with_capacity(1);
        vars.insert("count".into(), display.clone());
        Some((display, vars))
    }
}

#[cfg(test)]
mod tests {
    use super::{count_dirs, count_flatpak_at, count_records, pacman_db_path_from_conf};
    use std::io::Read;

    struct ShortReads<'a>(&'a [u8], usize);

    impl Read for ShortReads<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let len = buf.len().min(self.1);
            self.0.read(&mut buf[..len])
        }
    }

    #[test]
    fn counts_adjacent_markers_across_vector_and_read_boundaries() {
        let marker = b"<key>pkgver</key>";
        let mut input = vec![b'v'; 64 * 1024 - 5];
        input.extend_from_slice(marker);
        input.extend_from_slice(marker);
        input.extend_from_slice(&marker[..marker.len() - 1]);
        for size in [1, 7, 16, 31, 64 * 1024] {
            assert_eq!(
                count_records(ShortReads(&input, size), marker, [7, 8]),
                2,
                "read size {size}"
            );
        }
        assert_eq!(
            count_records(
                &b"\nPackage:first\nPackage:second\nPackag"[..],
                b"\nPackage:",
                [0, 1]
            ),
            2
        );
    }

    #[test]
    fn rejects_anchor_only_candidates_and_checks_every_vector_lane() {
        fn check<const N: usize>(marker: &[u8; N], anchors: [usize; 2]) {
            for offset in 0..64 {
                let mut input = vec![b'!'; offset + N + 32];
                for (i, &anchor) in anchors.iter().enumerate() {
                    input[offset + anchor] = marker[anchor];
                    assert_eq!(
                        count_records(input.as_slice(), marker, anchors),
                        0,
                        "lane {offset}, anchors {}",
                        i + 1
                    );
                }
                input[offset..offset + N].copy_from_slice(marker);
                assert_eq!(
                    count_records(input.as_slice(), marker, anchors),
                    1,
                    "lane {offset}"
                );
                input.truncate(offset + N);
                assert_eq!(
                    count_records(input.as_slice(), marker, anchors),
                    1,
                    "EOF at {offset}"
                );
            }
        }
        check(b"<key>pkgver</key>", [7, 8]);
        check(b"\nPackage:", [0, 1]);
        check(b"<string>installed</string>", [13, 14]);
    }

    #[test]
    fn counts_same_byte_anchor_across_read_boundaries() {
        let marker = b"<string>installed</string>";
        let mut input = vec![b'.'; 64 * 1024 - 7];
        input.extend_from_slice(marker);
        input.extend_from_slice(marker);
        input.extend_from_slice(&marker[..marker.len() - 1]);
        for size in [1, 7, 16, 31, 64 * 1024] {
            assert_eq!(
                count_records(ShortReads(&input, size), marker, [13, 14]),
                2,
                "read size {size}"
            );
        }
    }

    #[test]
    fn pacman_conf_byte_scan_matches_line_parse() {
        assert_eq!(
            pacman_db_path_from_conf(b"#DBPath = /nope\n[options]\nDBPath = /var/lib/pacman/\n"),
            Some(b"/var/lib/pacman/local".to_vec())
        );
        assert_eq!(
            pacman_db_path_from_conf(b"  DBPath=/custom/db  \nDBPath = /later\n"),
            Some(b"/custom/db/local".to_vec())
        );
        assert_eq!(pacman_db_path_from_conf(b"DBPath = \n"), None);
        assert_eq!(pacman_db_path_from_conf(b"RootDir = /\n"), None);
    }

    #[test]
    fn flatpak_and_count_dirs_preserve_counting_semantics() {
        let base = std::env::temp_dir().join(format!("omnifetch-pkg-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let mk = |rel: &str| {
            let dir = base.join(rel);
            std::fs::create_dir_all(&dir).unwrap();
            dir
        };
        // Counted: app + runtime with an active branch.
        std::fs::write(mk("app/org.example.App/x86_64/stable").join("active"), "").unwrap();
        std::fs::write(
            mk("runtime/org.freedesktop.Platform/x86_64/23.08").join("active"),
            "",
        )
        .unwrap();
        // Skipped: .Locale id, id without active, plain file id.
        std::fs::write(
            mk("app/org.example.App.Locale/x86_64/stable").join("active"),
            "",
        )
        .unwrap();
        mk("app/com.example.NoActive/x86_64/stable");
        std::fs::write(base.join("app/plain-file"), "").unwrap();
        // Symlink to a counted app must not count again (no link follow
        // in the directory checks, as with DirEntry::file_type).
        #[cfg(unix)]
        std::os::unix::fs::symlink(base.join("app/org.example.App"), base.join("app/link"))
            .unwrap();

        assert_eq!(count_flatpak_at(base.as_os_str().as_encoded_bytes()), 2);
        // app/ holds 4 real dirs (App, Locale, NoActive) + runtime sibling;
        // count_dirs on app: App, App.Locale, NoActive = 3, symlink excluded.
        assert_eq!(
            count_dirs(base.join("app").as_os_str().as_encoded_bytes()),
            3
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
