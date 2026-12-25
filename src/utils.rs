//! Fast sysfs, procfs, file and system helpers using direct libc and stack buffers without heap allocations.

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

#[cfg(target_arch = "x86_64")]
#[inline]
pub(crate) fn cpuid(leaf: u32, subleaf: u32) -> (u32, u32, u32, u32) {
    let (a, b, c, d): (u32, u64, u32, u32);
    unsafe {
        core::arch::asm!(
            "mov {saved}, rbx",
            "cpuid",
            "xchg {saved}, rbx",
            saved = out(reg) b,
            inout("eax") leaf => a,
            inout("ecx") subleaf => c,
            out("edx") d,
            options(nostack, nomem, preserves_flags)
        );
    }
    (a, b as u32, c, d)
}

/// Fast inline assembly for reading CPU time-stamp counter (RDTSC).
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn rdtsc() -> u64 {
    unsafe {
        let low: u32;
        let high: u32;
        core::arch::asm!("rdtsc", out("eax") low, out("edx") high, options(nomem, nostack));
        ((high as u64) << 32) | (low as u64)
    }
}

#[cfg(not(target_arch = "x86_64"))]
pub fn rdtsc() -> u64 {
    0
}
#[inline(always)]
pub fn u64_to_ascii(mut n: u64, buf: &mut [u8]) -> &str {
    if n == 0 {
        return "0";
    }
    let mut i = buf.len();
    while n > 0 && i > 0 {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    unsafe { std::str::from_utf8_unchecked(&buf[i..]) }
}

/// Parses an ASCII decimal prefix, ignoring leading spaces and tabs.
#[inline(always)]
pub fn parse_u64_bytes(bytes: &[u8]) -> Option<u64> {
    let mut digits = bytes
        .iter()
        .copied()
        .skip_while(|b| matches!(b, b' ' | b'\t'));
    let first = digits
        .next()?
        .checked_sub(b'0')
        .filter(|&digit| digit < 10)?;
    let mut value = u64::from(first);
    for b in digits.take_while(u8::is_ascii_digit) {
        value = value.checked_mul(10)?.checked_add(u64::from(b - b'0'))?;
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::{
        QtSource, SizeUnits, format_bytes_with, parse_gtk_content, parse_qt_content,
        parse_u64_bytes, toolkit_pair,
    };

    #[test]
    fn format_bytes_default_is_historical() {
        let d = SizeUnits::default();
        assert_eq!(format_bytes_with(0, d), "0 B");
        assert_eq!(format_bytes_with(512, d), "512 B");
        assert_eq!(format_bytes_with(1023, d), "1023 B");
        assert_eq!(format_bytes_with(1024, d), "1.00 KiB");
        assert_eq!(format_bytes_with(1536, d), "1.50 KiB");
        assert_eq!(format_bytes_with(1024 * 1024, d), "1.00 MiB");
        assert_eq!(
            format_bytes_with(3 * 1024 * 1024 * 1024 + 512 * 1024 * 1024, d),
            "3.50 GiB"
        );
        assert_eq!(format_bytes_with(1024u64.pow(4), d), "1.00 TiB");
        // No promotion on rounding, as before.
        assert_eq!(format_bytes_with(1024u64.pow(3) - 1, d), "1024.00 MiB");
        // Half-up fixed point, as before: 1.005 KiB-ish boundary.
        assert_eq!(format_bytes_with(1024 + 5, d), "1.00 KiB");
        assert_eq!(format_bytes_with(1024 + 6, d), "1.01 KiB");
    }

    #[test]
    fn format_bytes_si_and_ndigits() {
        let si = SizeUnits {
            si: true,
            ..Default::default()
        };
        assert_eq!(format_bytes_with(999, si), "999 B");
        assert_eq!(format_bytes_with(1000, si), "1.00 KB");
        assert_eq!(format_bytes_with(1024, si), "1.02 KB");
        assert_eq!(format_bytes_with(1_000_000, si), "1.00 MB");
        assert_eq!(format_bytes_with(1_073_741_824, si), "1.07 GB");
        assert_eq!(format_bytes_with(1_000_000_000_000, si), "1.00 TB");
        // Label and divisor always agree: 1 GiB is 1.07 GB, never 1.00 GB.
        let n0 = SizeUnits {
            ndigits: Some(0),
            ..Default::default()
        };
        assert_eq!(format_bytes_with(1536, n0), "2 KiB");
        assert_eq!(format_bytes_with(1024, n0), "1 KiB");
        let n1 = SizeUnits {
            ndigits: Some(1),
            ..Default::default()
        };
        assert_eq!(format_bytes_with(1536, n1), "1.5 KiB");
        let n4 = SizeUnits {
            ndigits: Some(4),
            ..Default::default()
        };
        assert_eq!(format_bytes_with(1536, n4), "1.5000 KiB");
        let nospace = SizeUnits {
            space_before_unit: false,
            ..Default::default()
        };
        assert_eq!(format_bytes_with(1536, nospace), "1.50KiB");
        assert_eq!(format_bytes_with(512, nospace), "512B");
    }

    #[test]
    fn parses_gtk_theme_icon_and_font() {
        let (icon, font, theme) = parse_gtk_content(
            "[Settings]\ngtk-theme-name = Yaru\ngtk-icon-theme-name=Yaru\ngtk-font-name = Sans 11\n",
        );
        assert_eq!(theme.as_deref(), Some("Yaru"));
        assert_eq!(icon.as_deref(), Some("Yaru"));
        assert_eq!(font.as_deref(), Some("Sans 11"));
        assert_eq!(parse_gtk_content("gtk-theme-name=\n").2, None);
    }

    #[test]
    fn parses_kdeglobals_theme_icons_font_cursor() {
        let values = parse_qt_content(
            "[General]\nColorScheme=BreezeDark\nfont=Noto Sans,10,-1,5,50,0,0,0,0,0\n\
             [KDE]\nwidgetStyle=Breeze\nLookAndFeelPackage=org.kde.breezedark.desktop\n\
             [Icons]\nTheme=breeze-dark\n[Mouse]\ncursorTheme=breeze_cursors\ncursorSize=24\n",
            QtSource::KdeGlobals,
        );
        assert_eq!(values.theme(), Some("Breeze"));
        assert_eq!(values.icon(), Some("breeze-dark"));
        assert_eq!(values.font(), Some("Noto Sans 10"));
        assert_eq!(values.cursor(), Some("breeze_cursors"));
        assert_eq!(values.cursor_size(), Some("24"));
        // Without a widget style the color scheme names the theme.
        let values = parse_qt_content(
            "[General]\nColorScheme=WhiteSurDark\n",
            QtSource::KdeGlobals,
        );
        assert_eq!(values.theme(), Some("WhiteSurDark"));
    }

    #[test]
    fn parses_qtct_and_kvantum() {
        let values = parse_qt_content(
            "[Appearance]\nstyle=kvantum\nicon_theme=WhiteSur\n\
             [Fonts]\ngeneral=\"Inter,11,-1,5,50,0,0,0,0,0\"\n",
            QtSource::QtCt,
        );
        assert_eq!(values.theme(), Some("kvantum"));
        assert_eq!(values.icon(), Some("WhiteSur"));
        assert_eq!(values.font(), Some("Inter 11"));
        let values = parse_qt_content("[General]\ntheme=WhiteSurDark\n", QtSource::Kvantum);
        assert_eq!(values.theme(), Some("WhiteSurDark"));
    }

    #[test]
    fn toolkit_pair_tags_only_differing_sides() {
        assert_eq!(
            toolkit_pair(Some("Breeze"), Some("WhiteSur-Dark")).as_deref(),
            Some("Breeze [Qt], WhiteSur-Dark [GTK]")
        );
        assert_eq!(
            toolkit_pair(Some("Breeze"), Some("Breeze")).as_deref(),
            Some("Breeze")
        );
        assert_eq!(toolkit_pair(None, Some("Yaru")).as_deref(), Some("Yaru"));
        assert_eq!(
            toolkit_pair(Some("Breeze"), None).as_deref(),
            Some("Breeze")
        );
        assert_eq!(toolkit_pair(None, None), None);
    }

    #[test]
    fn parses_meminfo_values_with_units_and_rejects_overflow() {
        assert_eq!(parse_u64_bytes(b"\t 8388608 kB"), Some(8_388_608));
        assert_eq!(parse_u64_bytes(b"12345678 kB"), Some(12_345_678));
        assert_eq!(parse_u64_bytes(b" 0 kB"), Some(0));
        assert_eq!(parse_u64_bytes(b"18446744073709551615 kB"), Some(u64::MAX));
        assert_eq!(parse_u64_bytes(b"18446744073709551616 kB"), None);
        assert_eq!(parse_u64_bytes(b"  kB"), None);
    }
}

/// SSE2/AVX-accelerated or SWAR byte finder for newlines and colons in procfs buffers
#[inline(always)]
pub fn find_byte(bytes: &[u8], needle: u8) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let mut i = 0;
        let len = bytes.len();
        let ptr = bytes.as_ptr();

        if cfg!(target_feature = "sse2") || is_x86_feature_detected!("sse2") {
            let needle_vec = core::arch::x86_64::_mm_set1_epi8(needle as i8);
            while i + 16 <= len {
                let chunk = core::arch::x86_64::_mm_loadu_si128(
                    ptr.add(i) as *const core::arch::x86_64::__m128i
                );
                let cmp = core::arch::x86_64::_mm_cmpeq_epi8(chunk, needle_vec);
                let mask = core::arch::x86_64::_mm_movemask_epi8(cmp);
                if mask != 0 {
                    let tz = mask.trailing_zeros() as usize;
                    return Some(i + tz);
                }
                i += 16;
            }
        }

        while i < len {
            if *bytes.get_unchecked(i) == needle {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    #[cfg(not(target_arch = "x86_64"))]
    bytes.iter().position(|&b| b == needle)
}

/// Returns the index just past the ANSI escape sequence starting at
/// `bytes[i]` (which must be `ESC`), or `i` unchanged when it is not.
/// The single implementation shared by the renderer's width scan and the
/// HTML/SVG export stripper. OSC sequences end at BEL or ST (`ESC \`);
/// after ST nothing further is consumed.
#[inline(always)]
pub fn skip_ansi(bytes: &[u8], mut i: usize) -> usize {
    let len = bytes.len();
    if i >= len || bytes[i] != 0x1B {
        return i;
    }
    i += 1;
    if i >= len {
        return i;
    }
    match bytes[i] {
        b'[' => {
            // CSI: ESC [ ... final byte 0x40..=0x7E
            i += 1;
            while i < len && (bytes[i] < 0x40 || bytes[i] > 0x7E) {
                i += 1;
            }
            if i < len {
                i += 1;
            }
        }
        b']' => {
            // OSC: ESC ] ... BEL or ST
            i += 1;
            while i < len && bytes[i] != 0x07 {
                if bytes[i] == 0x1B && i + 1 < len && bytes[i + 1] == b'\\' {
                    return i + 2;
                }
                i += 1;
            }
            if i < len {
                i += 1; // BEL
            }
        }
        b if b < 0x80 => {
            // Two-byte escape sequence (ASCII only).
            i += 1;
        }
        _ => {
            // ESC followed by a non-ASCII byte is not an escape
            // sequence; consume only the ESC so callers slicing a
            // &str at the returned index stay on a char boundary.
        }
    }
    i
}

/// Direct Linux syscalls. On x86_64 these trap with `syscall` and skip the
/// libc PLT/GOT path used by microfetch-style collectors. Other arches keep
/// the same signatures and fall back to libc, converting `-1`/`errno` into
/// the kernel's negative-errno return so callers can share one check.
pub mod raw_sys {
    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    fn libc_neg_errno() -> i64 {
        -(std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or(libc::EIO) as i64)
    }

    /// # Safety
    /// `buf` must point to `len` readable bytes.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub unsafe fn sys_write(fd: i32, buf: *const u8, len: usize) -> isize {
        let ret: isize;
        unsafe {
            core::arch::asm!(
                "syscall",
                in("rax") 1isize, // SYS_write
                in("rdi") fd as isize,
                in("rsi") buf as usize,
                in("rdx") len,
                lateout("rax") ret,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, preserves_flags)
            );
        }
        ret
    }

    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    pub unsafe fn sys_write(fd: i32, buf: *const u8, len: usize) -> isize {
        let n = unsafe { libc::write(fd, buf as *const libc::c_void, len) };
        if n < 0 { libc_neg_errno() as isize } else { n }
    }

    /// # Safety
    /// `path` must point to a NUL-terminated byte string.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub unsafe fn sys_openat(dfd: i32, path: *const u8, flags: i32, mode: i32) -> i64 {
        unsafe {
            let ret: i64;
            core::arch::asm!(
                "syscall",
                in("rax") 257i64, // SYS_openat
                in("rdi") dfd as i64,
                in("rsi") path,
                in("rdx") flags as i64,
                in("r10") mode as i64,
                lateout("rax") ret,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, preserves_flags)
            );
            ret
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    pub unsafe fn sys_openat(dfd: i32, path: *const u8, flags: i32, mode: i32) -> i64 {
        let fd = unsafe { libc::openat(dfd, path as *const libc::c_char, flags, mode) };
        if fd < 0 { libc_neg_errno() } else { fd as i64 }
    }

    /// # Safety
    /// `buf` must point to `count` writable bytes.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub unsafe fn sys_read(fd: i64, buf: *mut u8, count: usize) -> isize {
        unsafe {
            let ret: isize;
            core::arch::asm!(
                "syscall",
                in("rax") 0i64, // SYS_read
                in("rdi") fd,
                in("rsi") buf,
                in("rdx") count,
                lateout("rax") ret,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, preserves_flags)
            );
            ret
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    pub unsafe fn sys_read(fd: i64, buf: *mut u8, count: usize) -> isize {
        let n = unsafe { libc::read(fd as i32, buf as *mut libc::c_void, count) };
        if n < 0 { libc_neg_errno() as isize } else { n }
    }

    /// # Safety
    /// `fd` must be a file descriptor owned by the caller or otherwise valid to close.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub unsafe fn sys_close(fd: i64) -> i32 {
        unsafe {
            let ret: i32;
            core::arch::asm!(
                "syscall",
                in("rax") 3i64, // SYS_close
                in("rdi") fd,
                lateout("rax") ret,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, preserves_flags)
            );
            ret
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    pub unsafe fn sys_close(fd: i64) -> i32 {
        let rc = unsafe { libc::close(fd as i32) };
        if rc < 0 { libc_neg_errno() as i32 } else { rc }
    }

    /// # Safety
    /// `buf` must point to `count` writable bytes.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub unsafe fn sys_getdents64(fd: i32, buf: *mut u8, count: usize) -> isize {
        unsafe {
            let ret: isize;
            core::arch::asm!(
                "syscall",
                in("rax") 217i64, // SYS_getdents64
                in("rdi") fd as i64,
                in("rsi") buf,
                in("rdx") count,
                lateout("rax") ret,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, preserves_flags)
            );
            ret
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    pub unsafe fn sys_getdents64(fd: i32, buf: *mut u8, count: usize) -> isize {
        let n = unsafe { libc::syscall(libc::SYS_getdents64, fd, buf as *mut libc::c_void, count) };
        if n < 0 {
            libc_neg_errno() as isize
        } else {
            n as isize
        }
    }

    /// # Safety
    /// `path` must be NUL-terminated; `buf` must hold `bufsiz` writable bytes.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub unsafe fn sys_readlinkat(dfd: i32, path: *const u8, buf: *mut u8, bufsiz: usize) -> isize {
        unsafe {
            let ret: isize;
            core::arch::asm!(
                "syscall",
                in("rax") 267i64, // SYS_readlinkat
                in("rdi") dfd as i64,
                in("rsi") path,
                in("rdx") buf,
                in("r10") bufsiz,
                lateout("rax") ret,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, preserves_flags)
            );
            ret
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    pub unsafe fn sys_readlinkat(dfd: i32, path: *const u8, buf: *mut u8, bufsiz: usize) -> isize {
        let n = unsafe {
            libc::readlinkat(
                dfd,
                path as *const libc::c_char,
                buf as *mut libc::c_char,
                bufsiz,
            )
        };
        if n < 0 { libc_neg_errno() as isize } else { n }
    }

    /// # Safety
    /// `buf` must point to a writable `utsname`.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub unsafe fn sys_uname(buf: *mut libc::utsname) -> i32 {
        unsafe {
            let ret: i32;
            core::arch::asm!(
                "syscall",
                in("rax") 63i64, // SYS_uname
                in("rdi") buf,
                lateout("rax") ret,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, preserves_flags)
            );
            ret
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    pub unsafe fn sys_uname(buf: *mut libc::utsname) -> i32 {
        unsafe { libc::uname(buf) }
    }

    /// # Safety
    /// `buf` must point to a writable `sysinfo`.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub unsafe fn sys_sysinfo(buf: *mut libc::sysinfo) -> i32 {
        unsafe {
            let ret: i32;
            core::arch::asm!(
                "syscall",
                in("rax") 99i64, // SYS_sysinfo
                in("rdi") buf,
                lateout("rax") ret,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, preserves_flags)
            );
            ret
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    pub unsafe fn sys_sysinfo(buf: *mut libc::sysinfo) -> i32 {
        unsafe { libc::sysinfo(buf) }
    }

    /// # Safety
    /// `path` must be NUL-terminated; `buf` must point to a writable `statfs`.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub unsafe fn sys_statfs(path: *const u8, buf: *mut libc::statfs) -> i32 {
        unsafe {
            let ret: i32;
            core::arch::asm!(
                "syscall",
                in("rax") 137i64, // SYS_statfs
                in("rdi") path,
                in("rsi") buf,
                lateout("rax") ret,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, preserves_flags)
            );
            ret
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    pub unsafe fn sys_statfs(path: *const u8, buf: *mut libc::statfs) -> i32 {
        unsafe { libc::statfs(path as *const libc::c_char, buf) }
    }

    /// # Safety
    /// `path` must be NUL-terminated.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub unsafe fn sys_faccessat(dfd: i32, path: *const u8, mode: i32) -> i32 {
        unsafe {
            let ret: i32;
            core::arch::asm!(
                "syscall",
                in("rax") 269i64, // SYS_faccessat
                in("rdi") dfd as i64,
                in("rsi") path,
                in("rdx") mode as i64,
                lateout("rax") ret,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, preserves_flags)
            );
            ret
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    pub unsafe fn sys_faccessat(dfd: i32, path: *const u8, mode: i32) -> i32 {
        unsafe { libc::faccessat(dfd, path as *const libc::c_char, mode, 0) }
    }

    /// # Safety
    /// `path` must be NUL-terminated; `buf` must point to a writable `stat`.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub unsafe fn sys_newfstatat(
        dfd: i32,
        path: *const u8,
        buf: *mut libc::stat,
        flags: i32,
    ) -> i32 {
        unsafe {
            let ret: i32;
            core::arch::asm!(
                "syscall",
                in("rax") 262i64, // SYS_newfstatat
                in("rdi") dfd as i64,
                in("rsi") path,
                in("rdx") buf,
                in("r10") flags as i64,
                lateout("rax") ret,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, preserves_flags)
            );
            ret
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    pub unsafe fn sys_newfstatat(
        dfd: i32,
        path: *const u8,
        buf: *mut libc::stat,
        flags: i32,
    ) -> i32 {
        unsafe { libc::fstatat(dfd, path as *const libc::c_char, buf, flags) }
    }

    /// # Safety
    /// `buf` must point to a writable `stat`.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub unsafe fn sys_fstat(fd: i32, buf: *mut libc::stat) -> i32 {
        unsafe {
            let ret: i32;
            core::arch::asm!(
                "syscall",
                in("rax") 5i64, // SYS_fstat
                in("rdi") fd as i64,
                in("rsi") buf,
                lateout("rax") ret,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, preserves_flags)
            );
            ret
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    pub unsafe fn sys_fstat(fd: i32, buf: *mut libc::stat) -> i32 {
        unsafe { libc::fstat(fd, buf) }
    }

    /// # Safety
    /// `mask` must point to `size` writable bytes.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub unsafe fn sys_sched_getaffinity(pid: i32, size: usize, mask: *mut u8) -> isize {
        unsafe {
            let ret: isize;
            core::arch::asm!(
                "syscall",
                in("rax") 204i64, // SYS_sched_getaffinity
                in("rdi") pid as i64,
                in("rsi") size,
                in("rdx") mask,
                lateout("rax") ret,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, preserves_flags)
            );
            ret
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    pub unsafe fn sys_sched_getaffinity(pid: i32, size: usize, mask: *mut u8) -> isize {
        let n = unsafe { libc::syscall(libc::SYS_sched_getaffinity, pid, size, mask) };
        if n < 0 {
            libc_neg_errno() as isize
        } else {
            n as isize
        }
    }
}

const AT_FDCWD: i32 = -100;
const O_RDONLY_CLOEXEC: i32 = libc::O_RDONLY | libc::O_CLOEXEC;
const O_DIR_CLOEXEC: i32 = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;

#[inline(always)]
pub fn close_fd(fd: i32) {
    unsafe {
        raw_sys::sys_close(fd as i64);
    }
}

#[inline(always)]
pub(crate) fn openat_fd(dirfd: i32, path: *const u8, flags: i32) -> i32 {
    unsafe { raw_sys::sys_openat(dirfd, path, flags, 0) as i32 }
}

#[inline(always)]
pub(crate) fn read_fd(fd: i32, buf: *mut u8, count: usize) -> isize {
    loop {
        let n = unsafe { raw_sys::sys_read(fd as i64, buf, count) };
        if n != -(libc::EINTR as isize) {
            return n;
        }
    }
}

/// File size from `fstat`, or `None` when the fd is unusable.
pub fn fstat_size(fd: i32) -> Option<usize> {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { raw_sys::sys_fstat(fd, &mut st) } != 0 || st.st_size < 0 {
        return None;
    }
    Some(st.st_size as usize)
}

/// Read an open fd until EOF, capped at `max` bytes. A short read is
/// not treated as EOF: some filesystems return partial buffers.
pub fn read_fd_to_vec(fd: i32, hint: usize, max: usize) -> Option<Vec<u8>> {
    let mut buf = Vec::with_capacity(hint.min(max).max(1));
    loop {
        if buf.len() == buf.capacity() {
            if buf.capacity() >= max {
                let mut extra = [0u8; 1];
                return match read_fd(fd, extra.as_mut_ptr(), 1) {
                    0 => Some(buf),
                    _ => None,
                };
            }
            let grow = buf
                .capacity()
                .saturating_mul(2)
                .min(max)
                .max(buf.capacity() + 1);
            buf.reserve(grow - buf.capacity());
        }
        let spare = buf.spare_capacity_mut();
        let slice =
            unsafe { std::slice::from_raw_parts_mut(spare.as_mut_ptr() as *mut u8, spare.len()) };
        match read_fd(fd, slice.as_mut_ptr(), slice.len()) {
            n if n < 0 => return None,
            0 => return Some(buf),
            n => unsafe { buf.set_len(buf.len() + n as usize) },
        }
    }
}

unsafe extern "C" {
    static mut environ: *mut *mut libc::c_char;
}

/// Walk `environ` without libc `getenv`. The returned pointer is valid for
/// the rest of the process unless the environment is mutated.
fn getenv_ptr(name: &CStr) -> *const libc::c_char {
    let name_bytes = name.to_bytes();
    unsafe {
        let mut env = environ;
        if env.is_null() {
            return std::ptr::null();
        }
        loop {
            let entry = *env;
            if entry.is_null() {
                return std::ptr::null();
            }
            let mut i = 0usize;
            loop {
                let b = *entry.add(i) as u8;
                if i == name_bytes.len() {
                    if b == b'=' {
                        return entry.add(i + 1);
                    }
                    break;
                }
                if b != name_bytes[i] {
                    break;
                }
                i += 1;
            }
            env = env.add(1);
        }
    }
}

/// Zero-overhead stack-buffered file reader using direct Linux syscalls.
#[inline(always)]
pub fn read_small_file<'a>(path: &CStr, buf: &'a mut [u8]) -> Option<&'a [u8]> {
    if buf.is_empty() {
        return None;
    }
    let fd = openat_fd(AT_FDCWD, path.as_ptr() as *const u8, O_RDONLY_CLOEXEC);
    if fd < 0 {
        return None;
    }
    let n = read_fd(fd, buf.as_mut_ptr(), buf.len());
    close_fd(fd);
    if n > 0 {
        Some(&buf[..n as usize])
    } else {
        None
    }
}

/// Same as [`read_small_file`], but without zero-initializing the stack buffer first.
/// The returned slice only covers the bytes written by the kernel.
#[inline(always)]
pub fn read_small_file_uninit<'a, const N: usize>(
    path: &CStr,
    buf: &'a mut std::mem::MaybeUninit<[u8; N]>,
) -> Option<&'a [u8]> {
    let fd = openat_fd(AT_FDCWD, path.as_ptr() as *const u8, O_RDONLY_CLOEXEC);
    if fd < 0 {
        return None;
    }
    let ptr = buf.as_mut_ptr() as *mut u8;
    let n = read_fd(fd, ptr, N);
    close_fd(fd);
    if n > 0 {
        Some(unsafe { std::slice::from_raw_parts(ptr, n as usize) })
    } else {
        None
    }
}

/// Reads an entire file into a String with a preallocated small buffer.
#[inline]
pub fn read_to_string<P: AsRef<Path>>(path: P) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut s = String::with_capacity(256);
    file.read_to_string(&mut s).ok()?;
    Some(s)
}

/// Reads the first line of a file using direct syscalls and an SSE2 newline scan,
/// without reading the whole file into a heap string.
#[inline]
pub fn read_first_line<P: AsRef<Path>>(path: P) -> Option<String> {
    let raw = path.as_ref().as_os_str().as_bytes();
    let mut buf = std::mem::MaybeUninit::<[u8; 4096]>::uninit();
    let bytes = if raw.len() < 256 && !raw.contains(&0) {
        let mut cbuf = [0u8; 256];
        cbuf[..raw.len()].copy_from_slice(raw);
        let c_path = unsafe { CStr::from_bytes_with_nul_unchecked(&cbuf[..raw.len() + 1]) };
        read_small_file_uninit(c_path, &mut buf)?
    } else {
        let c_path = CString::new(raw).ok()?;
        read_small_file_uninit(&c_path, &mut buf)?
    };
    let end = find_byte(bytes, b'\n').unwrap_or(bytes.len());
    let line = std::str::from_utf8(&bytes[..end]).ok()?.trim();
    Some(line.to_string())
}

/// How byte sizes are rendered (`[units]` in the config).
///
/// The default is exactly the historical rendering: IEC binary units
/// (1024-based, `KiB`/`MiB`/`GiB`/`TiB`), two decimal digits, a space
/// before the unit. `si` switches to decimal units (1000-based,
/// `KB`/`MB`/`GB`/`TB`) with matching divisors — a `GB` label is never
/// paired with a 1024 divisor. `ndigits: None` keeps each call site's
/// built-in precision (2 here, 2/1/0 for the `gib`/`mib`/`kib`
/// template filters); `Some(n)` overrides it everywhere a size is
/// printed with a fraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeUnits {
    pub si: bool,
    pub ndigits: Option<u8>,
    pub space_before_unit: bool,
}

impl Default for SizeUnits {
    fn default() -> Self {
        Self {
            si: false,
            ndigits: None,
            space_before_unit: true,
        }
    }
}

/// Process-wide size rendering, set once from the config in `main`
/// before any module collects (prefetch threads included). Packed in
/// one atomic so the default run pays a single relaxed load per size:
/// bit 0 = si, bit 1 = space before unit, bits 8..16 = ndigits + 1
/// (0 = unset). The initial value is the historical default.
static SIZE_UNITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0b10);

pub fn set_size_units(units: SizeUnits) {
    let packed = (units.si as u32)
        | ((units.space_before_unit as u32) << 1)
        | (units.ndigits.map_or(0, |n| n as u32 + 1) << 8);
    SIZE_UNITS.store(packed, std::sync::atomic::Ordering::Relaxed);
}

pub fn size_units() -> SizeUnits {
    let packed = SIZE_UNITS.load(std::sync::atomic::Ordering::Relaxed);
    SizeUnits {
        si: packed & 1 != 0,
        ndigits: match (packed >> 8) & 0xff {
            0 => None,
            n => Some((n - 1) as u8),
        },
        space_before_unit: packed & 0b10 != 0,
    }
}

/// Format bytes into a human readable size in the configured units
/// (default: binary `B`, `KiB`, `MiB`, `GiB`, `TiB`, two decimals).
pub fn format_bytes(bytes: u64) -> String {
    let mut out = String::with_capacity(16);
    format_bytes_into_with(&mut out, bytes, size_units());
    out
}

/// Append [`format_bytes`] output to an existing string.
pub fn format_bytes_into(out: &mut String, bytes: u64) {
    format_bytes_into_with(out, bytes, size_units());
}

/// [`format_bytes`] with explicit units (the pure core; unit tests
/// exercise this so they never race on the process-wide setting).
#[allow(dead_code)] // exercised by unit tests; the bin crate formats via the global
pub fn format_bytes_with(bytes: u64, units: SizeUnits) -> String {
    let mut out = String::with_capacity(16);
    format_bytes_into_with(&mut out, bytes, units);
    out
}

pub fn format_bytes_into_with(out: &mut String, bytes: u64, units: SizeUnits) {
    let base: u64 = if units.si { 1000 } else { 1024 };
    let labels: [&str; 4] = if units.si {
        ["KB", "MB", "GB", "TB"]
    } else {
        ["KiB", "MiB", "GiB", "TiB"]
    };
    let space = if units.space_before_unit { " " } else { "" };
    let mut buf = [0u8; 24];
    if bytes < base {
        out.push_str(u64_to_ascii(bytes, &mut buf));
        out.push_str(space);
        out.push('B');
        return;
    }
    // Largest unit the value reaches; no promotion on rounding, as
    // before (1023.999 MiB renders "1024.00 MiB").
    let mut unit = base;
    let mut label = labels[0];
    for &next_label in &labels[1..] {
        let Some(next) = unit.checked_mul(base) else {
            break;
        };
        if bytes < next {
            break;
        }
        unit = next;
        label = next_label;
    }
    // Fixed-point rounding without f64 / core::fmt. With the default
    // ndigits this is the historical hundredths arithmetic verbatim.
    let ndigits = units.ndigits.unwrap_or(2).min(6) as u32;
    let scale = 10u128.pow(ndigits);
    let scaled = ((bytes as u128 * scale + (unit as u128 / 2)) / unit as u128) as u64;
    out.push_str(u64_to_ascii(scaled / scale as u64, &mut buf));
    if ndigits > 0 {
        out.push('.');
        let mut frac = scaled % scale as u64;
        let mut digits = [b'0'; 6];
        for slot in digits[..ndigits as usize].iter_mut().rev() {
            *slot = b'0' + (frac % 10) as u8;
            frac /= 10;
        }
        // SAFETY-free: digits are ASCII by construction.
        out.push_str(std::str::from_utf8(&digits[..ndigits as usize]).unwrap_or(""));
    }
    out.push_str(space);
    out.push_str(label);
}

/// Cached `/proc/meminfo` bytes for the lifetime of the process (shared by memory/swap/physicalmemory).
pub fn meminfo_bytes() -> Option<&'static [u8]> {
    static CACHE: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            let mut buf = std::mem::MaybeUninit::<[u8; 4096]>::uninit();
            read_small_file_uninit(c"/proc/meminfo", &mut buf).map(|b| b.to_vec())
        })
        .as_deref()
}

struct UnameFields {
    release: Option<String>,
    machine: Option<String>,
}

fn uname_fields() -> &'static UnameFields {
    static CACHE: std::sync::OnceLock<UnameFields> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| unsafe {
        let mut uts: libc::utsname = std::mem::zeroed();
        if raw_sys::sys_uname(&mut uts) != 0 {
            return UnameFields {
                release: None,
                machine: None,
            };
        }
        let field =
            |ptr: *const libc::c_char| std::ffi::CStr::from_ptr(ptr).to_string_lossy().into_owned();
        UnameFields {
            release: Some(field(uts.release.as_ptr())),
            machine: Some(field(uts.machine.as_ptr())),
        }
    })
}

/// Kernel release from a single process-wide `uname(2)` snapshot.
pub fn uname_release() -> Option<&'static str> {
    uname_fields().release.as_deref()
}

/// Machine architecture from a single process-wide `uname(2)` snapshot.
pub fn uname_machine() -> Option<&'static str> {
    uname_fields().machine.as_deref()
}

/// Get system uptime using zero-syscall vDSO `clock_gettime(CLOCK_BOOTTIME)`.
#[inline(always)]
pub fn get_uptime() -> Option<u64> {
    unsafe {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        if libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) == 0 {
            Some(ts.tv_sec as u64)
        } else {
            let mut info: std::mem::MaybeUninit<libc::sysinfo> = std::mem::MaybeUninit::uninit();
            if raw_sys::sys_sysinfo(info.as_mut_ptr()) == 0 {
                Some(info.assume_init().uptime as u64)
            } else {
                None
            }
        }
    }
}

/// Iterate a directory with one `getdents64` buffer on the stack, handing
/// the callback each entry name as bytes plus the directory fd for
/// relative `openat` lookups. Avoids `fs::read_dir`'s per-entry
/// `DirEntry`/`PathBuf` allocations and repeated absolute-path walks
/// through sysfs. Entries arrive in kernel order, same as `read_dir`.
/// Returns false when the directory cannot be opened.
pub fn scan_dir(path: &CStr, mut f: impl FnMut(&[u8], i32)) -> bool {
    scan_dir_while(path, |name, dirfd| {
        f(name, dirfd);
        true
    })
}

/// Like [`scan_dir`], but the callback returns false to stop early.
pub fn scan_dir_while(path: &CStr, mut f: impl FnMut(&[u8], i32) -> bool) -> bool {
    let fd = openat_fd(AT_FDCWD, path.as_ptr() as *const u8, O_DIR_CLOEXEC);
    if fd < 0 {
        return false;
    }
    let mut buf = std::mem::MaybeUninit::<[u8; 8192]>::uninit();
    let buf_ptr = buf.as_mut_ptr() as *mut u8;
    loop {
        let n = unsafe { raw_sys::sys_getdents64(fd, buf_ptr, 8192) };
        if n <= 0 {
            break;
        }
        let bytes = unsafe { std::slice::from_raw_parts(buf_ptr, n as usize) };
        let mut off = 0usize;
        while off + 19 <= bytes.len() {
            // linux_dirent64: ino(8) off(8) reclen(2) type(1) name[]
            let reclen = u16::from_le_bytes([bytes[off + 16], bytes[off + 17]]) as usize;
            if reclen < 19 || off + reclen > bytes.len() {
                break;
            }
            let name_field = &bytes[off + 19..off + reclen];
            let name_len = name_field
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(name_field.len());
            let name = &name_field[..name_len];
            if name != b"." && name != b".." && !f(name, fd) {
                close_fd(fd);
                return true;
            }
            off += reclen;
        }
    }
    close_fd(fd);
    true
}

/// Read the first line of `<dirfd>/<name><suffix>` into a stack buffer.
/// Returns the trimmed line bytes copied into `out` and their length.
pub fn read_line_at(dirfd: i32, name: &[u8], suffix: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut path = [0u8; 256];
    if name.len() + suffix.len() >= path.len() {
        return None;
    }
    path[..name.len()].copy_from_slice(name);
    path[name.len()..name.len() + suffix.len()].copy_from_slice(suffix);
    let fd = openat_fd(dirfd, path.as_ptr(), O_RDONLY_CLOEXEC);
    if fd < 0 {
        return None;
    }
    let mut buf = std::mem::MaybeUninit::<[u8; 1024]>::uninit();
    let ptr = buf.as_mut_ptr() as *mut u8;
    let n = read_fd(fd, ptr, 1024);
    close_fd(fd);
    if n <= 0 {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, n as usize) };
    let end = find_byte(bytes, b'\n').unwrap_or(bytes.len());
    let line = &bytes[..end];
    let start = line
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(line.len());
    let stop = line
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |i| i + 1);
    let trimmed = &line[start..stop];
    if trimmed.len() > out.len() {
        return None;
    }
    out[..trimmed.len()].copy_from_slice(trimmed);
    Some(trimmed.len())
}

/// `readlinkat` for `<dirfd>/<name><suffix>`, returning the final path
/// component (driver symlink targets are like `../../../bus/pci/drivers/x`).
pub fn readlink_name_at(dirfd: i32, name: &[u8], suffix: &[u8]) -> Option<String> {
    let mut path = [0u8; 256];
    if name.len() + suffix.len() >= path.len() {
        return None;
    }
    path[..name.len()].copy_from_slice(name);
    path[name.len()..name.len() + suffix.len()].copy_from_slice(suffix);
    let mut buf = [0u8; 512];
    let n = unsafe { raw_sys::sys_readlinkat(dirfd, path.as_ptr(), buf.as_mut_ptr(), buf.len()) };
    if n <= 0 {
        return None;
    }
    let target = &buf[..n as usize];
    let base = match target.iter().rposition(|&b| b == b'/') {
        Some(pos) => &target[pos + 1..],
        None => target,
    };
    if base.is_empty() {
        return None;
    }
    Some(String::from_utf8_lossy(base).into_owned())
}

/// `getenv` without scanning/allocating through `std::env::var`: returns
/// the trimmed value, or None when unset, empty, or not valid UTF-8
/// (matching `env::var` error handling for the callers that used it).
pub fn env_trimmed(name: &CStr) -> Option<String> {
    env_trimmed_str(name).map(str::to_owned)
}

pub fn env_present(name: &CStr) -> bool {
    !getenv_ptr(name).is_null()
}

/// FxHash-style hasher for internal maps keyed by short module/config
/// strings. SipHash (std default) costs more than the lookups are worth
/// at this scale; keys here are not attacker-controlled in a way that
/// needs DoS resistance (own config/cache files).
#[derive(Default)]
pub struct FastHasher {
    hash: u64,
}

impl std::hash::Hasher for FastHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;
        let mut hash = self.hash;
        let (chunks, rem) = bytes.as_chunks::<8>();
        for chunk in chunks {
            hash = (hash.rotate_left(5) ^ u64::from_le_bytes(*chunk)).wrapping_mul(SEED);
        }
        if !rem.is_empty() {
            let mut last = [0u8; 8];
            last[..rem.len()].copy_from_slice(rem);
            hash = (hash.rotate_left(5) ^ u64::from_le_bytes(last)).wrapping_mul(SEED);
        }
        self.hash = hash;
    }

    #[inline]
    fn write_u8(&mut self, n: u8) {
        self.write(&[n]);
    }

    #[inline]
    fn write_usize(&mut self, n: usize) {
        self.write(&n.to_ne_bytes());
    }
}

pub type FastMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<FastHasher>>;

/// Untrimmed `getenv` value as an owned String (None when unset/non-UTF-8).
pub fn env_string(name: &CStr) -> Option<String> {
    let ptr = getenv_ptr(name);
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .ok()
        .map(str::to_owned)
}

// ---------------------------------------------------------------------------
// Deep-opt slice B: nested/typed directory scans, exact integer parsing,
// getenv byte access and process-wide snapshots shared between collectors.
// Snapshots use OnceLock so prefetch worker threads (lm/packages) and the
// main thread can race to initialize them safely; the data is immutable
// after initialization and directory fds are kept open for relative
// openat lookups (same approach as the DMI dirfds).
// ---------------------------------------------------------------------------

/// Exact `str::parse::<u64>` equivalent on bytes (optional leading `+`,
/// digits only, overflow rejected). Input must already be trimmed.
#[inline]
pub fn parse_u64_exact(bytes: &[u8]) -> Option<u64> {
    let bytes = bytes.strip_prefix(b"+").unwrap_or(bytes);
    if bytes.is_empty() {
        return None;
    }
    let mut value = 0u64;
    for &b in bytes {
        let digit = b.checked_sub(b'0').filter(|&d| d < 10)?;
        value = value.checked_mul(10)?.checked_add(u64::from(digit))?;
    }
    Some(value)
}

/// Exact `str::parse::<i64>` equivalent on bytes (optional sign, digits
/// only, overflow rejected). Input must already be trimmed.
#[inline]
pub fn parse_i64_exact(bytes: &[u8]) -> Option<i64> {
    let (negative, digits) = match bytes.first() {
        Some(b'-') => (true, &bytes[1..]),
        Some(b'+') => (false, &bytes[1..]),
        _ => (false, bytes),
    };
    let magnitude = parse_u64_exact(digits)?;
    if negative {
        if magnitude == (i64::MAX as u64) + 1 {
            Some(i64::MIN)
        } else {
            i64::try_from(magnitude).ok().map(|v| -v)
        }
    } else {
        i64::try_from(magnitude).ok()
    }
}

/// ASCII case-insensitive substring search (`needle` must be lowercase).
#[inline]
pub fn contains_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.len() < needle.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

/// `Path::extension() == Some(ext)` equivalent for a bare file name.
#[inline]
pub fn has_extension(name: &[u8], ext: &[u8]) -> bool {
    let Some(dot) = name.iter().rposition(|&b| b == b'.') else {
        return false;
    };
    // A leading dot with no other dot is a hidden file, not an extension.
    dot > 0 && &name[dot + 1..] == ext
}

/// Raw `getenv` value bytes without `std::env::var`'s allocation and
/// UTF-8 validation. The environ block is stable for the lifetime of a
/// collect run, hence the `'static` slice; callers must not mutate the
/// environment concurrently (collectors never do).
pub fn env_bytes(name: &CStr) -> Option<&'static [u8]> {
    let ptr = getenv_ptr(name);
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { CStr::from_ptr(ptr) }.to_bytes())
    }
}

/// Trimmed `getenv` value as `&str` (None when unset/empty/non-UTF-8),
/// matching `env_trimmed` without allocating.
pub fn env_trimmed_str(name: &CStr) -> Option<&'static str> {
    let value = std::str::from_utf8(env_bytes(name)?).ok()?.trim();
    if value.is_empty() { None } else { Some(value) }
}

fn open_dir_cstr(path: &CStr) -> i32 {
    openat_fd(AT_FDCWD, path.as_ptr() as *const u8, O_DIR_CLOEXEC)
}

/// Open `<dirfd>/<name>` as a directory (name may contain `/`).
pub fn open_dir_at(dirfd: i32, name: &[u8]) -> Option<i32> {
    let mut path = [0u8; 512];
    if name.len() >= path.len() {
        let c = CString::new(name).ok()?;
        let fd = openat_fd(dirfd, c.as_ptr() as *const u8, O_DIR_CLOEXEC);
        return if fd >= 0 { Some(fd) } else { None };
    }
    path[..name.len()].copy_from_slice(name);
    let fd = openat_fd(dirfd, path.as_ptr(), O_DIR_CLOEXEC);
    if fd >= 0 { Some(fd) } else { None }
}

/// Open a directory by byte path (stack C string when it fits).
pub fn open_dir_bytes(path: &[u8]) -> Option<i32> {
    open_dir_at(libc::AT_FDCWD, path)
}

/// `Path::exists` equivalent for `<dirfd>/<name><suffix>` (follows links).
pub fn exists_at(dirfd: i32, name: &[u8], suffix: &[u8]) -> bool {
    let mut path = [0u8; 512];
    let total = name.len() + suffix.len();
    if total >= path.len() {
        let mut v = Vec::with_capacity(total);
        v.extend_from_slice(name);
        v.extend_from_slice(suffix);
        let Ok(c) = CString::new(v) else { return false };
        return unsafe { raw_sys::sys_faccessat(dirfd, c.as_ptr() as *const u8, libc::F_OK) == 0 };
    }
    path[..name.len()].copy_from_slice(name);
    path[name.len()..total].copy_from_slice(suffix);
    unsafe { raw_sys::sys_faccessat(dirfd, path.as_ptr(), libc::F_OK) == 0 }
}

/// `Path::exists` equivalent for a byte path (follows links).
pub fn exists_bytes(path: &[u8]) -> bool {
    exists_at(libc::AT_FDCWD, path, b"")
}

/// `Path::is_dir` equivalent for a byte path (follows links).
pub fn is_dir_bytes(path: &[u8]) -> bool {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    let rc = if path.len() < 512 {
        let mut buf = [0u8; 512];
        buf[..path.len()].copy_from_slice(path);
        unsafe { raw_sys::sys_newfstatat(AT_FDCWD, buf.as_ptr(), &mut st, 0) }
    } else {
        let Ok(c) = CString::new(path) else {
            return false;
        };
        unsafe { raw_sys::sys_newfstatat(AT_FDCWD, c.as_ptr() as *const u8, &mut st, 0) }
    };
    rc == 0 && st.st_mode & libc::S_IFMT == libc::S_IFDIR
}

/// `Path::is_file` equivalent for a byte path (follows links).
pub fn is_file_bytes(path: &[u8]) -> bool {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    let rc = if path.len() < 512 {
        let mut buf = [0u8; 512];
        buf[..path.len()].copy_from_slice(path);
        unsafe { raw_sys::sys_newfstatat(AT_FDCWD, buf.as_ptr(), &mut st, 0) }
    } else {
        let Ok(c) = CString::new(path) else {
            return false;
        };
        unsafe { raw_sys::sys_newfstatat(AT_FDCWD, c.as_ptr() as *const u8, &mut st, 0) }
    };
    rc == 0 && st.st_mode & libc::S_IFMT == libc::S_IFREG
}

/// Whether a directory entry is a directory, using the `d_type` from
/// getdents64 and falling back to `fstatat(AT_SYMLINK_NOFOLLOW)` for
/// DT_UNKNOWN. Matches `DirEntry::file_type().is_dir()` (no link follow).
#[inline]
pub fn entry_is_dir(dirfd: i32, name: &[u8], d_type: u8) -> bool {
    match d_type {
        libc::DT_DIR => true,
        libc::DT_UNKNOWN => {
            let mut path = [0u8; 512];
            if name.len() >= path.len() {
                let Ok(c) = CString::new(name) else {
                    return false;
                };
                let mut st: libc::stat = unsafe { std::mem::zeroed() };
                return unsafe {
                    raw_sys::sys_newfstatat(
                        dirfd,
                        c.as_ptr() as *const u8,
                        &mut st,
                        libc::AT_SYMLINK_NOFOLLOW,
                    ) == 0
                        && st.st_mode & libc::S_IFMT == libc::S_IFDIR
                };
            }
            path[..name.len()].copy_from_slice(name);
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            unsafe {
                raw_sys::sys_newfstatat(dirfd, path.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW)
                    == 0
                    && st.st_mode & libc::S_IFMT == libc::S_IFDIR
            }
        }
        _ => false,
    }
}

/// Scan an already-open directory fd with getdents64, handing the callback
/// each entry name, its `d_type` and the fd. The fd is NOT closed.
/// Callback returns false to stop early.
pub fn scan_dir_fd_typed_while(fd: i32, mut f: impl FnMut(&[u8], i32, u8) -> bool) {
    let mut buf = std::mem::MaybeUninit::<[u8; 8192]>::uninit();
    let buf_ptr = buf.as_mut_ptr() as *mut u8;
    loop {
        let n = unsafe { raw_sys::sys_getdents64(fd, buf_ptr, 8192) };
        if n <= 0 {
            break;
        }
        let bytes = unsafe { std::slice::from_raw_parts(buf_ptr, n as usize) };
        let mut off = 0usize;
        while off + 19 <= bytes.len() {
            let reclen = u16::from_le_bytes([bytes[off + 16], bytes[off + 17]]) as usize;
            if reclen < 19 || off + reclen > bytes.len() {
                break;
            }
            let d_type = bytes[off + 18];
            let name_field = &bytes[off + 19..off + reclen];
            let name_len = name_field
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(name_field.len());
            let name = &name_field[..name_len];
            if name != b"." && name != b".." && !f(name, fd, d_type) {
                return;
            }
            off += reclen;
        }
    }
}

/// Scan an already-open directory fd (fd is NOT closed).
pub fn scan_dir_fd_while(fd: i32, mut f: impl FnMut(&[u8], i32) -> bool) {
    scan_dir_fd_typed_while(fd, |name, dirfd, _| f(name, dirfd));
}

/// Like [`scan_dir_while`], but the callback also gets each entry's
/// `d_type`. Returns false when the directory cannot be opened.
pub fn scan_dir_typed_while(path: &CStr, f: impl FnMut(&[u8], i32, u8) -> bool) -> bool {
    let fd = open_dir_cstr(path);
    if fd < 0 {
        return false;
    }
    scan_dir_fd_typed_while(fd, f);
    close_fd(fd);
    true
}

/// Like [`scan_dir`], but the callback also gets each entry's `d_type`.
pub fn scan_dir_typed(path: &CStr, mut f: impl FnMut(&[u8], i32, u8)) -> bool {
    scan_dir_typed_while(path, |name, dirfd, d_type| {
        f(name, dirfd, d_type);
        true
    })
}

/// Scan the subdirectory `<dirfd>/<name>` (nested scan without building
/// absolute paths). Returns false when it cannot be opened.
pub fn scan_dir_at_while(dirfd: i32, name: &[u8], f: impl FnMut(&[u8], i32) -> bool) -> bool {
    let Some(fd) = open_dir_at(dirfd, name) else {
        return false;
    };
    scan_dir_fd_while(fd, f);
    close_fd(fd);
    true
}

/// Nested scan of `<dirfd>/<name>`; see [`scan_dir_at_while`].
pub fn scan_dir_at(dirfd: i32, name: &[u8], mut f: impl FnMut(&[u8], i32)) -> bool {
    scan_dir_at_while(dirfd, name, |entry, fd| {
        f(entry, fd);
        true
    })
}

/// Typed nested scan of `<dirfd>/<name>`.
pub fn scan_dir_at_typed_while(
    dirfd: i32,
    name: &[u8],
    f: impl FnMut(&[u8], i32, u8) -> bool,
) -> bool {
    let Some(fd) = open_dir_at(dirfd, name) else {
        return false;
    };
    scan_dir_fd_typed_while(fd, f);
    close_fd(fd);
    true
}

/// Typed nested scan of `<dirfd>/<name>` (all entries).
pub fn scan_dir_at_typed(dirfd: i32, name: &[u8], mut f: impl FnMut(&[u8], i32, u8)) -> bool {
    scan_dir_at_typed_while(dirfd, name, |entry, fd, d_type| {
        f(entry, fd, d_type);
        true
    })
}

/// Scan a directory given as a byte path. Returns false when it cannot
/// be opened.
pub fn scan_dir_bytes_while(path: &[u8], f: impl FnMut(&[u8], i32) -> bool) -> bool {
    let Some(fd) = open_dir_bytes(path) else {
        return false;
    };
    scan_dir_fd_while(fd, f);
    close_fd(fd);
    true
}

/// Typed scan of a directory given as a byte path.
pub fn scan_dir_bytes_typed_while(path: &[u8], f: impl FnMut(&[u8], i32, u8) -> bool) -> bool {
    let Some(fd) = open_dir_bytes(path) else {
        return false;
    };
    scan_dir_fd_typed_while(fd, f);
    close_fd(fd);
    true
}

/// Read up to `buf.len()` bytes of `<dirfd>/<name><suffix>` into `buf`.
/// Returns the byte count; a count equal to `buf.len()` may mean the
/// file is longer (callers that care fall back to a heap read). Returns
/// None when the file cannot be opened or is empty.
pub fn read_file_at(dirfd: i32, name: &[u8], suffix: &[u8], buf: &mut [u8]) -> Option<usize> {
    let mut path = [0u8; 512];
    let total = name.len() + suffix.len();
    let fd = if total >= path.len() {
        let mut v = Vec::with_capacity(total);
        v.extend_from_slice(name);
        v.extend_from_slice(suffix);
        let c = CString::new(v).ok()?;
        openat_fd(dirfd, c.as_ptr() as *const u8, O_RDONLY_CLOEXEC)
    } else {
        path[..name.len()].copy_from_slice(name);
        path[name.len()..total].copy_from_slice(suffix);
        openat_fd(dirfd, path.as_ptr(), O_RDONLY_CLOEXEC)
    };
    if fd < 0 {
        return None;
    }
    let mut filled = 0usize;
    while filled < buf.len() {
        let n = read_fd(fd, buf[filled..].as_mut_ptr(), buf.len() - filled);
        if n <= 0 {
            break;
        }
        filled += n as usize;
    }
    close_fd(fd);
    if filled > 0 { Some(filled) } else { None }
}

/// Read up to `buf.len()` bytes of a file given as a byte path.
pub fn read_file_bytes(path: &[u8], buf: &mut [u8]) -> Option<usize> {
    read_file_at(libc::AT_FDCWD, path, b"", buf)
}

/// Split `XDG_DATA_DIRS` once per process (empty components dropped,
/// duplicates removed keeping first occurrence, invalid UTF-8 treated
/// as unset to match the previous `env::var` callers).
pub fn xdg_data_dirs() -> &'static [Vec<u8>] {
    static CACHE: std::sync::OnceLock<Vec<Vec<u8>>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let mut dirs: Vec<Vec<u8>> = Vec::new();
        if let Some(raw) = env_bytes(c"XDG_DATA_DIRS")
            && std::str::from_utf8(raw).is_ok()
        {
            for part in raw.split(|&b| b == b':') {
                if !part.is_empty() && !dirs.iter().any(|d| d == part) {
                    dirs.push(part.to_vec());
                }
            }
        }
        dirs
    })
}

// --- Shared collector snapshots -------------------------------------------

/// One PCI device from the shared `/sys/bus/pci/devices` scan (gpu +
/// gpudriver). `driver` is only resolved for display-class devices.
pub struct PciDevice {
    pub name: String,
    pub class: Vec<u8>,
    pub driver: Option<String>,
}

struct PciSnapshot {
    dirfd: i32,
    devices: Vec<PciDevice>,
}

fn pci_snapshot() -> &'static PciSnapshot {
    static CACHE: std::sync::OnceLock<PciSnapshot> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let dirfd = open_dir_cstr(c"/sys/bus/pci/devices");
        let mut devices = Vec::new();
        if dirfd >= 0 {
            let mut line = [0u8; 128];
            scan_dir_fd_while(dirfd, |name, fd| {
                if let Some(n) = read_line_at(fd, name, b"/class", &mut line) {
                    let class = line[..n].to_vec();
                    let driver = if class.starts_with(b"0x03") {
                        readlink_name_at(fd, name, b"/driver")
                    } else {
                        None
                    };
                    devices.push(PciDevice {
                        name: String::from_utf8_lossy(name).into_owned(),
                        class,
                        driver,
                    });
                }
                true
            });
        }
        PciSnapshot { dirfd, devices }
    })
}

/// Shared PCI scan in kernel order; entries whose `class` cannot be read
/// are omitted (both gpu and gpudriver skipped those).
pub fn pci_devices() -> &'static [PciDevice] {
    &pci_snapshot().devices
}

/// Dirfd of `/sys/bus/pci/devices` for relative lookups (-1 if absent).
pub fn pci_dirfd() -> i32 {
    pci_snapshot().dirfd
}

/// One DRM entry from the shared `/sys/class/drm` scan (display +
/// resolution + monitor, plus the gpu/gpudriver card fallback).
/// Connector `active`/`mode` are resolved during the scan; the EDID
/// name and card driver are resolved lazily once, on first use.
pub struct DrmEntry {
    pub name: String,
    pub is_connector: bool,
    pub active: bool,
    pub mode: Option<String>,
    dirfd: i32,
    driver: std::sync::OnceLock<Option<String>>,
    edid_name: std::sync::OnceLock<Option<String>>,
}

impl DrmEntry {
    /// Driver of a `card<N>` entry (`device/driver` symlink target name).
    pub fn driver(&self) -> Option<&str> {
        self.driver
            .get_or_init(|| readlink_name_at(self.dirfd, self.name.as_bytes(), b"/device/driver"))
            .as_deref()
    }

    /// Monitor name from the EDID descriptor block, if present.
    pub fn edid_name(&self) -> Option<&str> {
        self.edid_name
            .get_or_init(|| {
                let mut data = [0u8; 128];
                let n = read_file_at(self.dirfd, self.name.as_bytes(), b"/edid", &mut data)?;
                if n < 128 {
                    return None;
                }
                for offset in [54usize, 72, 90, 108] {
                    let block = &data[offset..offset + 18];
                    if block[0] == 0 && block[1] == 0 && block[2] == 0 && block[3] == 0xFC {
                        let name = String::from_utf8_lossy(&block[5..18])
                            .trim_end_matches(|c: char| {
                                c == '\n' || c == '\r' || c == ' ' || c == '\0'
                            })
                            .to_string();
                        if !name.is_empty() {
                            return Some(name);
                        }
                    }
                }
                None
            })
            .as_deref()
    }
}

/// Shared DRM scan in kernel order (connectors and plain cards only).
pub fn drm_entries() -> &'static [DrmEntry] {
    static CACHE: std::sync::OnceLock<Vec<DrmEntry>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let dirfd = open_dir_cstr(c"/sys/class/drm");
        let mut entries = Vec::new();
        if dirfd < 0 {
            return entries;
        }
        let mut line = [0u8; 128];
        scan_dir_fd_while(dirfd, |name, fd| {
            if !name.starts_with(b"card") {
                return true;
            }
            let is_connector = name.contains(&b'-');
            let (mut active, mut mode) = (false, None);
            if is_connector {
                let status_ok = read_line_at(fd, name, b"/status", &mut line)
                    .map(|n| &line[..n] == b"connected")
                    .unwrap_or(false);
                if status_ok {
                    let disabled = read_line_at(fd, name, b"/enabled", &mut line)
                        .map(|n| &line[..n] == b"disabled")
                        .unwrap_or(false);
                    active = !disabled;
                }
                if active
                    && let Some(n) = read_line_at(fd, name, b"/modes", &mut line)
                    && n > 0
                {
                    mode = Some(String::from_utf8_lossy(&line[..n]).into_owned());
                }
            }
            entries.push(DrmEntry {
                name: String::from_utf8_lossy(name).into_owned(),
                is_connector,
                active,
                mode,
                dirfd,
                driver: std::sync::OnceLock::new(),
                edid_name: std::sync::OnceLock::new(),
            });
            true
        });
        entries
    })
}

/// One `/sys/class/power_supply` entry (battery + poweradapter share
/// the scan and the `type` read; the rest stays per-module/lazy).
pub struct PowerSupply {
    pub name: String,
    pub kind: String,
}

struct PowerSupplySnapshot {
    dirfd: i32,
    entries: Vec<PowerSupply>,
}

fn power_supply_snapshot() -> &'static PowerSupplySnapshot {
    static CACHE: std::sync::OnceLock<PowerSupplySnapshot> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let dirfd = open_dir_cstr(c"/sys/class/power_supply");
        let mut entries = Vec::new();
        if dirfd >= 0 {
            let mut line = [0u8; 128];
            scan_dir_fd_while(dirfd, |name, fd| {
                let kind = read_line_at(fd, name, b"/type", &mut line)
                    .map(|n| String::from_utf8_lossy(&line[..n]).into_owned())
                    .unwrap_or_default();
                entries.push(PowerSupply {
                    name: String::from_utf8_lossy(name).into_owned(),
                    kind,
                });
                true
            });
        }
        PowerSupplySnapshot { dirfd, entries }
    })
}

pub fn power_supplies() -> &'static [PowerSupply] {
    &power_supply_snapshot().entries
}

pub fn power_supply_dirfd() -> i32 {
    power_supply_snapshot().dirfd
}

/// One parsed block of `/proc/bus/input/devices` (keyboard + mouse +
/// touchpad share a single read and parse). Raw `N: Name=` lines are
/// kept verbatim because the three collectors extract the name with
/// slightly different trimming rules.
pub struct InputDevice {
    pub name_lines: Vec<String>,
    pub uniq: Option<String>,
    pub ev_rep: bool,
    pub key_a: bool,
    pub has_handlers: bool,
    pub block_contains_mouse: bool,
    pub block_contains_event: bool,
}

/// Parse `/proc/bus/input/devices` content into per-device blocks.
pub fn parse_input_devices(content: &str) -> Vec<InputDevice> {
    let mut devices = Vec::new();
    for block in content.split("\n\n") {
        let mut device = InputDevice {
            name_lines: Vec::new(),
            uniq: None,
            ev_rep: false,
            key_a: false,
            has_handlers: block.contains("Handlers="),
            block_contains_mouse: block.contains("mouse"),
            block_contains_event: block.contains("event"),
        };
        for line in block.lines() {
            if line.starts_with("N: Name=") {
                device.name_lines.push(line.to_string());
            } else if let Some(rest) = line.strip_prefix("U: Uniq=") {
                let u = rest.trim();
                if !u.is_empty() {
                    device.uniq = Some(u.to_string());
                }
            } else if let Some(rest) = line.strip_prefix("B: EV=") {
                if let Ok(ev) = u64::from_str_radix(rest.trim(), 16) {
                    device.ev_rep = (ev & (1 << 20)) != 0; // EV_REP
                }
            } else if let Some(rest) = line.strip_prefix("B: KEY=")
                && let Some(last_word) = rest.split_whitespace().last()
                && let Ok(low) = u64::from_str_radix(last_word, 16)
            {
                device.key_a = (low & (1 << 30)) != 0; // KEY_A
            }
        }
        devices.push(device);
    }
    devices
}

/// Shared parsed `/proc/bus/input/devices` snapshot (None when the
/// file cannot be read, matching the previous `read_to_string`).
pub fn input_devices() -> Option<&'static [InputDevice]> {
    static CACHE: std::sync::OnceLock<Option<Vec<InputDevice>>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| read_to_string("/proc/bus/input/devices").map(|c| parse_input_devices(&c)))
        .as_deref()
}

/// Entry names of `/sys/class/bluetooth` in kernel order (bluetooth +
/// bluetoothradio share the scan). Empty when the directory is absent.
pub fn bluetooth_names() -> &'static [String] {
    static CACHE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let mut names = Vec::new();
        scan_dir(c"/sys/class/bluetooth", |name, _| {
            names.push(String::from_utf8_lossy(name).into_owned());
        });
        names
    })
}

struct InputClassSnapshot {
    dirfd: i32,
    names: Vec<String>,
}

fn input_class_snapshot() -> &'static InputClassSnapshot {
    static CACHE: std::sync::OnceLock<InputClassSnapshot> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let dirfd = open_dir_cstr(c"/sys/class/input");
        let mut names = Vec::new();
        if dirfd >= 0 {
            scan_dir_fd_while(dirfd, |name, _| {
                // The previous collectors used `file_name().to_str()` and
                // skipped non-UTF-8 names; keep that filter.
                if let Ok(name) = std::str::from_utf8(name) {
                    names.push(name.to_string());
                }
                true
            });
        }
        InputClassSnapshot { dirfd, names }
    })
}

/// Entry names of `/sys/class/input` in kernel order (mouse + gamepad
/// share the scan; each filters and sorts its own prefix).
pub fn input_class_names() -> &'static [String] {
    &input_class_snapshot().names
}

pub fn input_class_dirfd() -> i32 {
    input_class_snapshot().dirfd
}

/// One network interface with a lazily-read, shared `operstate`
/// (netadapter + netio).
pub struct NetIface {
    pub name: String,
    dirfd: i32,
    state: std::sync::OnceLock<Option<String>>,
}

impl NetIface {
    pub fn operstate(&self) -> Option<&str> {
        self.state
            .get_or_init(|| {
                let mut line = [0u8; 64];
                read_line_at(self.dirfd, self.name.as_bytes(), b"/operstate", &mut line)
                    .map(|n| String::from_utf8_lossy(&line[..n]).into_owned())
            })
            .as_deref()
    }
}

/// Shared `/sys/class/net` scan in kernel order.
pub fn net_ifaces() -> &'static [NetIface] {
    static CACHE: std::sync::OnceLock<Vec<NetIface>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let dirfd = open_dir_cstr(c"/sys/class/net");
        let mut ifaces = Vec::new();
        if dirfd >= 0 {
            scan_dir_fd_while(dirfd, |name, _| {
                ifaces.push(NetIface {
                    name: String::from_utf8_lossy(name).into_owned(),
                    dirfd,
                    state: std::sync::OnceLock::new(),
                });
                true
            });
        }
        ifaces
    })
}

/// GTK settings values shared by icons + font + theme. The collectors
/// search overlapping candidate files in different orders. Candidates
/// are parsed lazily, at most once each, and each collector stops at
/// its own first winner: a font-only run never opens icon-only
/// candidates (and vice versa), so an unreadable or FIFO candidate
/// past the winner cannot block or slow the run.
pub struct GtkSettings {
    candidates: Vec<GtkCandidate>,
    icon: std::sync::OnceLock<Option<String>>,
    font: std::sync::OnceLock<Option<String>>,
    theme: std::sync::OnceLock<Option<String>>,
}

struct GtkCandidate {
    path: Vec<u8>,
    icon_rank: Option<usize>,
    font_rank: Option<usize>,
    theme_rank: Option<usize>,
    parsed: std::sync::OnceLock<Option<GtkFileValues>>,
}

/// (icon, font, theme) parsed from one settings.ini/gtkrc.
type GtkFileValues = (Option<String>, Option<String>, Option<String>);

impl GtkSettings {
    pub fn icon(&self) -> Option<&str> {
        self.icon
            .get_or_init(|| self.winner(|c| c.icon_rank, |v| &v.0))
            .as_deref()
    }

    pub fn font(&self) -> Option<&str> {
        self.font
            .get_or_init(|| self.winner(|c| c.font_rank, |v| &v.1))
            .as_deref()
    }

    pub fn theme(&self) -> Option<&str> {
        self.theme
            .get_or_init(|| self.winner(|c| c.theme_rank, |v| &v.2))
            .as_deref()
    }

    fn winner(
        &self,
        rank: fn(&GtkCandidate) -> Option<usize>,
        value: fn(&GtkFileValues) -> &Option<String>,
    ) -> Option<String> {
        let mut ranked: Vec<&GtkCandidate> = self
            .candidates
            .iter()
            .filter(|c| rank(c).is_some())
            .collect();
        ranked.sort_by_key(|c| rank(c));
        for candidate in ranked {
            if let Some(values) = candidate.parsed()
                && let Some(value) = value(values)
            {
                return Some(value.clone());
            }
        }
        None
    }
}

impl GtkCandidate {
    fn parsed(&self) -> Option<&GtkFileValues> {
        self.parsed
            .get_or_init(|| parse_gtk_file(&self.path))
            .as_ref()
    }
}

/// Parse one settings.ini/gtkrc candidate into (icon, font, theme),
/// first non-empty value per key. None when unreadable or not UTF-8.
fn parse_gtk_file(path: &[u8]) -> Option<GtkFileValues> {
    let mut buf = [0u8; 8192];
    let heap;
    let content: &str = match read_file_bytes(path, &mut buf) {
        Some(n) if n < buf.len() => std::str::from_utf8(&buf[..n]).ok()?,
        Some(_) => {
            // Oversized settings file: heap fallback keeps the
            // previous read_to_string semantics.
            let path_str = std::str::from_utf8(path).ok()?;
            heap = read_to_string(path_str)?;
            &heap
        }
        None => return None,
    };
    Some(parse_gtk_content(content))
}

fn parse_gtk_content(content: &str) -> GtkFileValues {
    let mut file_icon: Option<String> = None;
    let mut file_font: Option<String> = None;
    let mut file_theme: Option<String> = None;
    for line in content.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "gtk-icon-theme-name" if file_icon.is_none() => {
                let name = value.trim().trim_matches(['"', '\'']);
                if !name.is_empty() {
                    file_icon = Some(name.to_string());
                }
            }
            "gtk-font-name" if file_font.is_none() => {
                let name = value.trim().trim_matches('\'').trim_matches('"');
                if !name.is_empty() {
                    file_font = Some(name.to_string());
                }
            }
            "gtk-theme-name" if file_theme.is_none() => {
                let name = value.trim().trim_matches(['"', '\'']);
                if !name.is_empty() {
                    file_theme = Some(name.to_string());
                }
            }
            _ => {}
        }
        if file_icon.is_some() && file_font.is_some() && file_theme.is_some() {
            break;
        }
    }
    (file_icon, file_font, file_theme)
}

pub fn gtk_settings() -> &'static GtkSettings {
    static CACHE: std::sync::OnceLock<GtkSettings> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let mut candidates: Vec<GtkCandidate> = Vec::new();
        let add = |path: Vec<u8>,
                   icon_rank: Option<usize>,
                   font_rank: Option<usize>,
                   theme_rank: Option<usize>,
                   candidates: &mut Vec<GtkCandidate>| {
            if let Some(existing) = candidates.iter_mut().find(|c| c.path == path) {
                if existing.icon_rank.is_none() {
                    existing.icon_rank = icon_rank;
                }
                if existing.font_rank.is_none() {
                    existing.font_rank = font_rank;
                }
                if existing.theme_rank.is_none() {
                    existing.theme_rank = theme_rank;
                }
            } else {
                candidates.push(GtkCandidate {
                    path,
                    icon_rank,
                    font_rank,
                    theme_rank,
                    parsed: std::sync::OnceLock::new(),
                });
            }
        };
        let join = |base: &[u8], rel: &[u8]| -> Vec<u8> {
            // PathBuf::join semantics for a relative component.
            if base.is_empty() {
                return rel.to_vec();
            }
            let mut path = base.to_vec();
            if !path.ends_with(b"/") {
                path.push(b'/');
            }
            path.extend_from_slice(rel);
            path
        };
        let mut icon_rank = 0usize;
        let mut font_rank = 0usize;
        if let Some(xdg) = env_bytes(c"XDG_CONFIG_HOME").filter(|s| !s.is_empty()) {
            for gtk in [b"gtk-4.0/settings.ini".as_slice(), b"gtk-3.0/settings.ini"] {
                // Font ranks follow the same XDG-first order as
                // icon/theme; the font collector historically only
                // looked under HOME, missing a relocated
                // XDG_CONFIG_HOME entirely.
                add(
                    join(xdg, gtk),
                    Some(icon_rank),
                    Some(font_rank),
                    Some(icon_rank),
                    &mut candidates,
                );
                icon_rank += 1;
                font_rank += 1;
            }
        }
        // icons: HOME filtered non-empty; font: HOME present (even empty,
        // which yields relative ".config/..." paths).
        let home = env_bytes(c"HOME");
        if let Some(home) = home.filter(|s| !s.is_empty()) {
            for gtk in [
                b".config/gtk-4.0/settings.ini".as_slice(),
                b".config/gtk-3.0/settings.ini",
                b".gtkrc-2.0",
            ] {
                add(
                    join(home, gtk),
                    Some(icon_rank),
                    None,
                    Some(icon_rank),
                    &mut candidates,
                );
                icon_rank += 1;
            }
        }
        if let Some(dirs) = env_bytes(c"XDG_CONFIG_DIRS").filter(|s| !s.is_empty()) {
            for dir in dirs.split(|&b| b == b':') {
                for gtk in [b"gtk-4.0/settings.ini".as_slice(), b"gtk-3.0/settings.ini"] {
                    add(
                        join(dir, gtk),
                        Some(icon_rank),
                        None,
                        Some(icon_rank),
                        &mut candidates,
                    );
                    icon_rank += 1;
                }
            }
        }
        for path in [
            b"/etc/xdg/gtk-3.0/settings.ini".as_slice(),
            b"/etc/gtk-3.0/settings.ini",
            b"/etc/gtk-2.0/gtkrc",
        ] {
            add(
                path.to_vec(),
                Some(icon_rank),
                None,
                Some(icon_rank),
                &mut candidates,
            );
            icon_rank += 1;
        }
        if let Some(home) = home {
            for gtk in [
                b".config/gtk-4.0/settings.ini".as_slice(),
                b".config/gtk-3.0/settings.ini",
                b".gtkrc-2.0",
            ] {
                add(
                    join(home, gtk),
                    None,
                    Some(font_rank),
                    None,
                    &mut candidates,
                );
                font_rank += 1;
            }
        }

        GtkSettings {
            candidates,
            icon: std::sync::OnceLock::new(),
            font: std::sync::OnceLock::new(),
            theme: std::sync::OnceLock::new(),
        }
    })
}

/// Qt/KDE appearance values shared by theme + icons + font + cursor:
/// the Qt counterpart of [`GtkSettings`]. Sources, in an order chosen
/// by the session (KDE / `QT_QPA_PLATFORMTHEME=kde` reads
/// `kdeglobals` first, `qt6ct`/`qt5ct` platform themes read their
/// own config first, otherwise qt6ct, qt5ct, then kdeglobals):
///
/// - `~/.config/kdeglobals` — `[KDE] widgetStyle`,
///   `[General] ColorScheme`/`font`, `[Icons] Theme`,
///   `[Mouse] cursorTheme`/`cursorSize`;
/// - `~/.config/qt6ct/qt6ct.conf`, `~/.config/qt5ct/qt5ct.conf` —
///   `[Appearance] style`/`icon_theme`, `[Fonts] general`;
/// - `~/.config/Kvantum/kvantum.kvconfig` — `[General] theme`, only
///   consulted to name the actual Kvantum theme when the selected
///   style is Kvantum.
///
/// The snapshot is built lazily on first use (none of the visual
/// modules are in the default set, so the default run reads none of
/// these files), candidates are parsed in order until every field
/// is known, and missing fields are filled from later candidates
/// (qtct has no cursor, kdeglobals does). `QT_STYLE_OVERRIDE` wins
/// over the file style, as it does for Qt itself.
pub struct QtSettings {
    theme: Option<String>,
    icon: Option<String>,
    font: Option<String>,
    cursor: Option<String>,
    cursor_size: Option<String>,
}

impl QtSettings {
    pub fn theme(&self) -> Option<&str> {
        self.theme.as_deref()
    }
    pub fn icon(&self) -> Option<&str> {
        self.icon.as_deref()
    }
    pub fn font(&self) -> Option<&str> {
        self.font.as_deref()
    }
    pub fn cursor(&self) -> Option<&str> {
        self.cursor.as_deref()
    }
    pub fn cursor_size(&self) -> Option<&str> {
        self.cursor_size.as_deref()
    }
    fn complete(&self) -> bool {
        self.theme.is_some()
            && self.icon.is_some()
            && self.font.is_some()
            && self.cursor.is_some()
            && self.cursor_size.is_some()
    }
    fn fill_from(&mut self, other: QtSettings) {
        if self.theme.is_none() {
            self.theme = other.theme;
        }
        if self.icon.is_none() {
            self.icon = other.icon;
        }
        if self.font.is_none() {
            self.font = other.font;
        }
        if self.cursor.is_none() {
            self.cursor = other.cursor;
        }
        if self.cursor_size.is_none() {
            self.cursor_size = other.cursor_size;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum QtSource {
    KdeGlobals,
    QtCt,
    Kvantum,
}

pub fn qt_settings() -> &'static QtSettings {
    static CACHE: std::sync::OnceLock<QtSettings> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        // Config dirs in XDG order, as byte paths like gtk_settings.
        let mut dirs: Vec<Vec<u8>> = Vec::with_capacity(2);
        if let Some(xdg) = env_bytes(c"XDG_CONFIG_HOME").filter(|s| !s.is_empty()) {
            dirs.push(xdg.to_vec());
        }
        if let Some(home) = env_bytes(c"HOME").filter(|s| !s.is_empty()) {
            let mut dir = home.to_vec();
            if !dir.ends_with(b"/") {
                dir.push(b'/');
            }
            dir.extend_from_slice(b".config");
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        let join = |base: &[u8], rel: &[u8]| -> Vec<u8> {
            let mut path = base.to_vec();
            if !path.ends_with(b"/") {
                path.push(b'/');
            }
            path.extend_from_slice(rel);
            path
        };
        // Source order by session: the platform theme that actually
        // configures Qt apps wins; kdeglobals is last (not first) on
        // a non-KDE session so a stale file cannot outvote qtct.
        let platform = env_trimmed_str(c"QT_QPA_PLATFORMTHEME")
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let kde_session = platform.starts_with("kde")
            || env_bytes(c"XDG_CURRENT_DESKTOP")
                .is_some_and(|v| contains_ignore_ascii_case(v, b"kde"));
        let order: [(QtSource, &[u8]); 4] = if kde_session {
            [
                (QtSource::KdeGlobals, b"kdeglobals"),
                (QtSource::QtCt, b"qt6ct/qt6ct.conf"),
                (QtSource::QtCt, b"qt5ct/qt5ct.conf"),
                (QtSource::Kvantum, b"Kvantum/kvantum.kvconfig"),
            ]
        } else if platform == "qt5ct" {
            [
                (QtSource::QtCt, b"qt5ct/qt5ct.conf"),
                (QtSource::QtCt, b"qt6ct/qt6ct.conf"),
                (QtSource::KdeGlobals, b"kdeglobals"),
                (QtSource::Kvantum, b"Kvantum/kvantum.kvconfig"),
            ]
        } else {
            [
                (QtSource::QtCt, b"qt6ct/qt6ct.conf"),
                (QtSource::QtCt, b"qt5ct/qt5ct.conf"),
                (QtSource::KdeGlobals, b"kdeglobals"),
                (QtSource::Kvantum, b"Kvantum/kvantum.kvconfig"),
            ]
        };
        let mut settings = QtSettings {
            theme: None,
            icon: None,
            font: None,
            cursor: None,
            cursor_size: None,
        };
        let mut kvantum_theme: Option<String> = None;
        for (source, rel) in order {
            if settings.complete() {
                break;
            }
            if source == QtSource::Kvantum {
                // Only worth opening when Kvantum is the selected
                // style; otherwise the file is stale decoration.
                let override_style = env_trimmed_str(c"QT_STYLE_OVERRIDE");
                let effective = override_style.or(settings.theme.as_deref());
                if !effective.is_some_and(|style| style.eq_ignore_ascii_case("kvantum")) {
                    break;
                }
            }
            for dir in &dirs {
                let path = join(dir, rel);
                let Some(values) = parse_qt_file(&path, source) else {
                    continue;
                };
                if source == QtSource::Kvantum {
                    kvantum_theme = values.theme;
                } else {
                    settings.fill_from(values);
                }
                break; // first existing file per source wins
            }
        }
        // A Kvantum style name alone says nothing; name the theme
        // Kvantum is configured with. A stale kvantum.kvconfig under
        // a non-Kvantum style is ignored.
        let style_override = env_trimmed_str(c"QT_STYLE_OVERRIDE").map(str::to_string);
        let effective_style = style_override.as_deref().or(settings.theme.as_deref());
        if effective_style.is_some_and(|style| style.eq_ignore_ascii_case("kvantum")) {
            if let Some(theme) = kvantum_theme {
                settings.theme = Some(theme);
            }
        } else if let Some(style) = style_override {
            settings.theme = Some(style);
        }
        settings
    })
}

fn parse_qt_file(path: &[u8], source: QtSource) -> Option<QtSettings> {
    let mut buf = [0u8; 8192];
    let heap;
    let content: &str = match read_file_bytes(path, &mut buf) {
        Some(n) if n < buf.len() => std::str::from_utf8(&buf[..n]).ok()?,
        Some(_) => {
            let path_str = std::str::from_utf8(path).ok()?;
            heap = read_to_string(path_str)?;
            &heap
        }
        None => return None,
    };
    Some(parse_qt_content(content, source))
}

/// Iterate INI `section`/`key`/`value` triples (kdeglobals and qtct
/// configs are INI; values may be quoted, comments start with `#`
/// or `;`).
fn ini_entries(content: &str) -> impl Iterator<Item = (&str, &str, &str)> {
    let mut section = "";
    content.lines().filter_map(move |line| {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            return None;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = name.trim();
            return None;
        }
        let (key, value) = line.split_once('=')?;
        let value = value.trim().trim_matches('"').trim_matches('\'').trim();
        if value.is_empty() {
            return None;
        }
        Some((section, key.trim(), value))
    })
}

/// Qt font string (`Noto Sans,10,-1,5,50,0,0,0,0,0`) -> `Noto Sans 10`,
/// matching the GTK font format (`Sans 11`).
fn format_qt_font(value: &str) -> String {
    let mut parts = value.split(',');
    let name = parts.next().unwrap_or(value).trim();
    match parts
        .next()
        .and_then(|size| size.trim().parse::<f64>().ok())
    {
        Some(size) if size > 0.0 => {
            if size.fract() == 0.0 {
                format!("{name} {}", size as i64)
            } else {
                format!("{name} {size}")
            }
        }
        _ => name.to_string(),
    }
}

fn parse_qt_content(content: &str, source: QtSource) -> QtSettings {
    let mut values = QtSettings {
        theme: None,
        icon: None,
        font: None,
        cursor: None,
        cursor_size: None,
    };
    // kdeglobals theme precedence within the file: widget style,
    // then color scheme, then the look-and-feel package.
    let mut color_scheme: Option<String> = None;
    let mut look_and_feel: Option<String> = None;
    for (section, key, value) in ini_entries(content) {
        match (source, section, key) {
            (QtSource::KdeGlobals, "KDE", "widgetStyle") => {
                values.theme.get_or_insert_with(|| value.to_string());
            }
            (QtSource::KdeGlobals, "General", "ColorScheme") => {
                color_scheme.get_or_insert_with(|| value.to_string());
            }
            (QtSource::KdeGlobals, "KDE", "LookAndFeelPackage") => {
                let package = value
                    .strip_prefix("org.kde.")
                    .unwrap_or(value)
                    .strip_suffix(".desktop")
                    .unwrap_or(value.strip_prefix("org.kde.").unwrap_or(value));
                look_and_feel.get_or_insert_with(|| package.to_string());
            }
            (QtSource::KdeGlobals, "General", "font") => {
                values.font.get_or_insert_with(|| format_qt_font(value));
            }
            (QtSource::KdeGlobals, "Icons", "Theme") => {
                values.icon.get_or_insert_with(|| value.to_string());
            }
            (QtSource::KdeGlobals, "Mouse", "cursorTheme") => {
                values.cursor.get_or_insert_with(|| value.to_string());
            }
            (QtSource::KdeGlobals, "Mouse", "cursorSize") => {
                values.cursor_size.get_or_insert_with(|| value.to_string());
            }
            (QtSource::QtCt, "Appearance", "style") => {
                values.theme.get_or_insert_with(|| value.to_string());
            }
            (QtSource::QtCt, "Appearance", "icon_theme") => {
                values.icon.get_or_insert_with(|| value.to_string());
            }
            (QtSource::QtCt, "Appearance", "cursor_theme") => {
                values.cursor.get_or_insert_with(|| value.to_string());
            }
            (QtSource::QtCt, "Appearance", "cursor_size") => {
                values.cursor_size.get_or_insert_with(|| value.to_string());
            }
            (QtSource::QtCt, "Fonts", "general") => {
                values.font.get_or_insert_with(|| format_qt_font(value));
            }
            (QtSource::Kvantum, "General", "theme") => {
                values.theme.get_or_insert_with(|| value.to_string());
            }
            _ => {}
        }
    }
    if values.theme.is_none() {
        values.theme = color_scheme.or(look_and_feel);
    }
    values
}

/// Display value for a toolkit pair (theme/icons/font): both sides
/// when they differ (`Breeze [Qt], WhiteSur-Dark [GTK]`, like
/// fastfetch), the plain name when only one side is known or both
/// agree — the common KDE case, where KDE writes matching GTK
/// settings, stays as terse as the old GTK-only output.
pub fn toolkit_pair(qt: Option<&str>, gtk: Option<&str>) -> Option<String> {
    match (qt, gtk) {
        (Some(qt), Some(gtk)) if qt != gtk => Some(format!("{qt} [Qt], {gtk} [GTK]")),
        (Some(qt), _) => Some(qt.to_string()),
        (None, Some(gtk)) => Some(gtk.to_string()),
        (None, None) => None,
    }
}

/// Shared `/proc/mounts` bytes (disk + btrfs; `/proc/self/mounts` is
/// the same file). UTF-8 validated, matching both previous readers.
pub fn mounts_bytes() -> Option<&'static [u8]> {
    static CACHE: std::sync::OnceLock<Option<Box<[u8]>>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            let mut buf = std::mem::MaybeUninit::<[u8; 32768]>::uninit();
            match read_small_file_uninit(c"/proc/mounts", &mut buf) {
                Some(b) if b.len() < 32768 => std::str::from_utf8(b).ok().map(|_| Box::from(b)),
                _ => read_to_string("/proc/mounts").map(|s| s.into_bytes().into_boxed_slice()),
            }
        })
        .as_deref()
}

/// One hwmon device with a lazily-read, shared `name` (cputemp + lm;
/// lm runs on a prefetch thread, hence the OnceLock per entry).
pub struct Hwmon {
    pub name: String,
    dirfd: i32,
    sensor_name: std::sync::OnceLock<Option<String>>,
}

impl Hwmon {
    pub fn sensor_name(&self) -> Option<&str> {
        self.sensor_name
            .get_or_init(|| {
                let mut line = [0u8; 128];
                read_line_at(self.dirfd, self.name.as_bytes(), b"/name", &mut line)
                    .map(|n| String::from_utf8_lossy(&line[..n]).into_owned())
            })
            .as_deref()
    }
}

struct HwmonSnapshot {
    dirfd: i32,
    entries: Vec<Hwmon>,
    present: bool,
}

fn hwmon_snapshot() -> &'static HwmonSnapshot {
    static CACHE: std::sync::OnceLock<HwmonSnapshot> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let dirfd = open_dir_cstr(c"/sys/class/hwmon");
        let mut entries = Vec::new();
        if dirfd >= 0 {
            scan_dir_fd_while(dirfd, |name, _| {
                entries.push(Hwmon {
                    name: String::from_utf8_lossy(name).into_owned(),
                    dirfd,
                    sensor_name: std::sync::OnceLock::new(),
                });
                true
            });
        }
        HwmonSnapshot {
            dirfd,
            entries,
            present: dirfd >= 0,
        }
    })
}

/// Shared `/sys/class/hwmon` scan in kernel order.
pub fn hwmons() -> &'static [Hwmon] {
    &hwmon_snapshot().entries
}

/// Whether `/sys/class/hwmon` could be opened (lm returns None when
/// the directory is missing, even though an empty one also yields
/// None via the no-sensors path).
pub fn hwmon_dir_present() -> bool {
    hwmon_snapshot().present
}

pub fn hwmon_dirfd() -> i32 {
    hwmon_snapshot().dirfd
}

/// Parsed `/proc/meminfo` snapshot (memory + swap + physicalmemory).
/// All values are bytes (kB fields scaled by 1024, as before). Kernel
/// meminfo keys are unique; the first occurrence wins here, which
/// matches the previous early-exit readers on real meminfo.
#[derive(Default)]
pub struct MemInfo {
    pub total: u64,
    pub available: u64,
    pub mem_free: u64,
    pub buffers: u64,
    pub cached: u64,
    pub sreclaimable: u64,
    pub shmem: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

pub fn meminfo() -> Option<&'static MemInfo> {
    static CACHE: std::sync::OnceLock<Option<MemInfo>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            let bytes = meminfo_bytes()?;
            let mut info = MemInfo::default();
            let mut seen = [false; 9];
            for line in bytes.split(|&b| b == b'\n') {
                // Dispatch on the first byte; most lines are irrelevant.
                let (slot, field, skip): (usize, &mut u64, usize) = match line.first() {
                    Some(b'M') if line.starts_with(b"MemTotal:") => (0, &mut info.total, 9),
                    Some(b'M') if line.starts_with(b"MemAvailable:") => {
                        (1, &mut info.available, 13)
                    }
                    Some(b'M') if line.starts_with(b"MemFree:") => (2, &mut info.mem_free, 8),
                    Some(b'B') if line.starts_with(b"Buffers:") => (3, &mut info.buffers, 8),
                    Some(b'C') if line.starts_with(b"Cached:") => (4, &mut info.cached, 7),
                    Some(b'S') if line.starts_with(b"SReclaimable:") => {
                        (5, &mut info.sreclaimable, 13)
                    }
                    Some(b'S') if line.starts_with(b"Shmem:") => (6, &mut info.shmem, 6),
                    Some(b'S') if line.starts_with(b"SwapTotal:") => (7, &mut info.swap_total, 10),
                    Some(b'S') if line.starts_with(b"SwapFree:") => (8, &mut info.swap_free, 9),
                    _ => continue,
                };
                if !seen[slot]
                    && let Some(num) = parse_u64_bytes(&line[skip..])
                {
                    *field = num * 1024;
                    seen[slot] = true;
                }
            }
            Some(info)
        })
        .as_ref()
}

/// Shared `/proc/loadavg` bytes (loadavg + cpuusage).
pub fn loadavg_bytes() -> Option<&'static [u8]> {
    static CACHE: std::sync::OnceLock<Option<Box<[u8]>>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            let mut buf = [0u8; 128];
            read_small_file(c"/proc/loadavg", &mut buf).map(Box::from)
        })
        .as_deref()
}

/// Shared `/sys/devices/system/cpu/online` bytes (cpuusage + cpucache).
/// Only a complete read (trailing newline within the buffer) is
/// cached as Some, matching cpuusage's previous completeness check.
pub fn cpu_online_bytes() -> Option<&'static [u8]> {
    static CACHE: std::sync::OnceLock<Option<Box<[u8]>>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            let mut buf = [0u8; 4096];
            read_small_file(c"/sys/devices/system/cpu/online", &mut buf)
                .filter(|bytes| bytes.ends_with(b"\n"))
                .map(Box::from)
        })
        .as_deref()
}

struct BlockSnapshot {
    dirfd: i32,
    physical: Vec<String>,
}

fn block_snapshot() -> &'static BlockSnapshot {
    static CACHE: std::sync::OnceLock<BlockSnapshot> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let dirfd = open_dir_cstr(c"/sys/block");
        let mut physical = Vec::new();
        if dirfd >= 0 {
            scan_dir_fd_while(dirfd, |name, fd| {
                // Virtual devices excluded by both physicaldisk and
                // diskio; the rest need a backing `device` entry.
                if name.starts_with(b"loop")
                    || name.starts_with(b"ram")
                    || name.starts_with(b"zram")
                    || name.starts_with(b"dm-")
                {
                    return true;
                }
                if name.len() + 7 < 256 && exists_at(fd, name, b"/device") {
                    physical.push(String::from_utf8_lossy(name).into_owned());
                }
                true
            });
        }
        BlockSnapshot { dirfd, physical }
    })
}

/// Physical whole disks under `/sys/block` (physicaldisk + diskio),
/// in kernel order.
pub fn physical_block_names() -> &'static [String] {
    &block_snapshot().physical
}

pub fn block_dirfd() -> i32 {
    block_snapshot().dirfd
}

/// `getpwuid(getuid())` snapshot (users + shell). `getpwuid` returns
/// a pointer to static storage and is not thread-safe; resolving it
/// once through OnceLock also serializes the first call.
pub struct PasswdEntry {
    pub name: Option<String>,
    pub shell: Option<String>,
    /// GECOS field (`pw_gecos`), raw: the full name is the part
    /// before the first comma. Only read by `title` when its
    /// template asks for `{full_user_name}`, so the default run
    /// never pays for the lookup through this field.
    pub gecos: Option<String>,
}

pub fn passwd_entry() -> &'static PasswdEntry {
    static CACHE: std::sync::OnceLock<PasswdEntry> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() {
            return PasswdEntry {
                name: None,
                shell: None,
                gecos: None,
            };
        }
        let field = |ptr: *const libc::c_char| {
            if ptr.is_null() {
                None
            } else {
                Some(CStr::from_ptr(ptr).to_string_lossy().into_owned())
            }
        };
        PasswdEntry {
            name: field((*pw).pw_name),
            shell: field((*pw).pw_shell),
            gecos: field((*pw).pw_gecos),
        }
    })
}

/// Whether `/sys/firmware/efi` exists (bios + bootmgr share one stat).
pub fn efi_present() -> bool {
    static CACHE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| exists_bytes(b"/sys/firmware/efi"))
}

/// Container marker files (containers + bootmgr share the stats):
/// `/.dockerenv` => Docker, `/run/.containerenv` => Podman.
pub fn container_marker() -> Option<&'static str> {
    static CACHE: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        if exists_bytes(b"/.dockerenv") {
            Some("Docker")
        } else if exists_bytes(b"/run/.containerenv") {
            Some("Podman")
        } else {
            None
        }
    })
}

/// File content read into a caller stack buffer, with a heap fallback
/// only when the file does not fit.
pub enum FileContent<'a> {
    Stack(&'a [u8]),
    Heap(Vec<u8>),
}

impl std::ops::Deref for FileContent<'_> {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            FileContent::Stack(bytes) => bytes,
            FileContent::Heap(bytes) => bytes,
        }
    }
}

/// Read `<dirfd>/<name><suffix>` into `buf`; heap-read the whole file
/// only when it fills the buffer. None when it cannot be opened/read
/// or is empty.
pub fn read_file_at_cow<'a>(
    dirfd: i32,
    name: &[u8],
    suffix: &[u8],
    buf: &'a mut [u8],
) -> Option<FileContent<'a>> {
    match read_file_at(dirfd, name, suffix, buf) {
        Some(n) if n < buf.len() => Some(FileContent::Stack(&buf[..n])),
        Some(_) => {
            use std::io::Read as _;
            use std::os::unix::io::FromRawFd as _;
            let mut path = [0u8; 512];
            let total = name.len() + suffix.len();
            let fd = if total >= path.len() {
                let mut v = Vec::with_capacity(total);
                v.extend_from_slice(name);
                v.extend_from_slice(suffix);
                let c = CString::new(v).ok()?;
                openat_fd(dirfd, c.as_ptr() as *const u8, O_RDONLY_CLOEXEC)
            } else {
                path[..name.len()].copy_from_slice(name);
                path[name.len()..total].copy_from_slice(suffix);
                openat_fd(dirfd, path.as_ptr(), O_RDONLY_CLOEXEC)
            };
            if fd < 0 {
                return None;
            }
            let mut content = Vec::new();
            let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
            file.read_to_end(&mut content).ok()?;
            Some(FileContent::Heap(content))
        }
        None => None,
    }
}

/// Extract a JSON string value for a constant quoted-key pattern such
/// as `b"\"library_path\""`, without formatting the pattern per file.
/// Same lenient scan as the previous per-module extractors: first
/// occurrence of the key, then `:` then a quoted value.
pub fn json_str_value<'a>(json: &'a [u8], quoted_key: &[u8]) -> Option<&'a [u8]> {
    let idx = json
        .windows(quoted_key.len())
        .position(|w| w == quoted_key)?;
    let rest = &json[idx + quoted_key.len()..];
    let colon = rest.iter().position(|&b| b == b':')?;
    let after_colon = &rest[colon + 1..];
    let start = after_colon
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(after_colon.len());
    let after_quote = after_colon[start..].strip_prefix(b"\"")?;
    let end = after_quote.iter().position(|&b| b == b'"')?;
    Some(&after_quote[..end])
}

/// Number of CPUs this process may run on, from one `sched_getaffinity`
/// syscall (cached process-wide; affinity does not change during a run
/// this short). Falls back to the online CPU count, then to 1.
pub fn affinity_cores() -> usize {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CORES.get_or_init(|| {
        // 1024-bit mask, the kernel's usual CPU_SETSIZE.
        let mut mask = [0u64; 16];
        let ret = unsafe {
            raw_sys::sys_sched_getaffinity(
                0,
                std::mem::size_of_val(&mask),
                mask.as_mut_ptr().cast(),
            )
        };
        // The raw syscall returns the number of mask bytes copied
        // (the libc wrapper translates that to 0); errors are negative.
        if ret > 0 {
            let count: u32 = mask.iter().map(|word| word.count_ones()).sum();
            if count > 0 {
                return count as usize;
            }
        }
        let online = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
        if online > 0 { online as usize } else { 1 }
    })
}

/// Extra worker threads the process may use beyond the main thread:
/// `affinity_cores() - 1`, so main + workers never oversubscribe the
/// CPUs we are allowed on. Network threads are I/O-bound and are not
/// charged against this budget by callers.
pub fn local_worker_budget() -> usize {
    affinity_cores().saturating_sub(1)
}
