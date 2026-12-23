//! Fast /dev/shm binary session cache.
//!
//! Format v3: a 64-byte header, a hash-sorted 16-byte-per-record index,
//! then the records. The whole file is read once into a retained buffer
//! owned by [`CacheManager`]; wanted records are resolved to slots
//! (offsets into that buffer) at load, so a cache hit is an array access
//! plus a TTL compare — no per-hit hashing, binary search, decoding, or
//! allocation. Values are borrowed `&str` slices of the buffer; metadata
//! is decoded only when a caller actually asks for it. Records written
//! during the run live in a small overlay vector and shadow retained
//! records with the same id; unloaded records are copied to the new file
//! as slices of the retained buffer (the file is never re-opened).
//!
//! The header carries everything invalidation needs, so loading costs
//! one open/read/close of the cache file plus at most two `statx` calls
//! (config fingerprint, the one package database that existed at save
//! time) instead of an `fstat`, a boot_id read, and four package probes:
//!
//! ```text
//!  0.. 4  magic "OMNC"
//!  4.. 8  version = 3
//!  8..16  saved_at_ns   realtime clock at save (diagnostics/future use)
//! 16..24  boot_epoch_ns realtime - CLOCK_BOOTTIME at save (i64)
//! 24..32  config_fp     fingerprint of the config file (0 = no config)
//! 32..40  pkg_mtime_ns  mtime of the package database below (0 = none)
//! 40..44  record count
//! 44      pkg_kind      0 none, 1 pacman, 2 dpkg, 3 rpm, 4 xbps
//! 45..64  reserved, zero
//! ```
//!
//! Invalidation, checked against the header after the single read:
//! - boot epoch moved by more than a second (reboot, clock step, VM
//!   snapshot restore). `/dev/shm` is tmpfs and does not survive a
//!   reboot anyway; this also covers persistent mounts. A clock step
//!   therefore costs one cold run, which is the safe direction.
//! - config fingerprint differs: the cache was saved under a different
//!   config file (different inode/device, mtime, or size), a config
//!   appeared, or the config was removed. This is stricter than the v2
//!   "config mtime newer than cache mtime" rule: switching `--config`
//!   to an older file now invalidates instead of serving entries (e.g.
//!   cached `[values]` overrides) from the other config. Within one
//!   config identity the precedence is unchanged: a cache hit still
//!   shadows a `[values]` override, exactly as before.
//! - the recorded package database changed mtime or disappeared, or a
//!   database appeared where none existed. Only the recorded database
//!   is probed on the warm path; secondary managers (flatpak, snap,
//!   apk, emerge, a second of the four) still rely on the packages TTL,
//!   as they did before.
//!
//! A cache with a bad magic/version (including v2) or a truncated index
//! is ignored and overwritten on save, as before. A file larger than
//! [`MAX_BUFFERED_CACHE`] is likewise ignored instead of streamed; real
//! caches are a few KiB.
//!
//! Empty-value records are negative (unavailable-module) entries, as in
//! v2. Positive entries are never empty because `set` rejects them.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

const CACHE_DIR: &str = "/dev/shm/omnifetch";
const MAGIC: &[u8; 4] = b"OMNC";
const VERSION: u32 = 3;
const HEADER_SIZE: usize = 64;
const INDEX_ENTRY: usize = 16;
const MAX_RECORDS: usize = 4096;
/// Retained-buffer cap. Larger files are treated as foreign/corrupt and
/// ignored (overwritten on save) rather than streamed record by record.
const MAX_BUFFERED_CACHE: usize = 256 * 1024;
/// Boot-epoch tolerance. The two vDSO clock reads jitter by well under
/// a microsecond and NTP slewing moves both clocks together, so one
/// second is generous; a larger move means reboot or a clock step.
const BOOT_EPOCH_EPSILON_NS: i64 = 1_000_000_000;

const AT_FDCWD: i32 = -100;
const AT_STATX_DONT_SYNC: i32 = 0x4000;
const STATX_MTIME: u32 = 0x40;
const STATX_INO: u32 = 0x100;
const STATX_SIZE: u32 = 0x200;

/// Package databases tracked for invalidation, in probe order. The
/// pacman entry is the `local` directory, whose mtime changes when
/// package directories are added/removed; the old `db.lck` only exists
/// mid-transaction, so a completed install used to go unnoticed.
const PKG_DBS: [(u8, &std::ffi::CStr); 4] = [
    (1, c"/var/lib/pacman/local"),
    (2, c"/var/lib/dpkg/status"),
    (3, c"/var/lib/rpm/rpmdb.sqlite"),
    (4, c"/var/db/xbps"),
];

#[inline]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Mix one word into a fingerprint (splitmix64-style finalizer steps).
#[inline]
fn mix(mut h: u64, word: u64) -> u64 {
    h ^= word.wrapping_add(0x9e3779b97f4a7c15);
    h = h.wrapping_mul(0xbf58476d1ce4e5b9);
    h ^= h >> 27;
    h
}

fn clock_ns(clock: libc::clockid_t) -> Option<i128> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(clock, &mut ts) } != 0 {
        return None;
    }
    Some(ts.tv_sec as i128 * 1_000_000_000 + ts.tv_nsec as i128)
}

fn now_ns() -> u64 {
    if let Some(ns) = clock_ns(libc::CLOCK_REALTIME)
        && ns >= 0
    {
        return ns as u64;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

fn now_secs() -> u64 {
    now_ns() / 1_000_000_000
}

/// Unix time at which this boot started: realtime minus boottime
/// (boottime includes suspend, as does realtime, so the difference is
/// stable across suspend/resume). 0 when the clocks cannot be read;
/// a stored 0 disables the boot check rather than invalidating.
fn boot_epoch_ns() -> i64 {
    let (Some(realtime), Some(boottime)) = (
        clock_ns(libc::CLOCK_REALTIME),
        clock_ns(libc::CLOCK_BOOTTIME),
    ) else {
        return 0;
    };
    (realtime - boottime).clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

#[derive(Clone, Copy)]
struct StatxInfo {
    mtime_ns: u64,
    ino: u64,
    dev_major: u32,
    dev_minor: u32,
    size: u64,
}

/// `statx` with `AT_STATX_DONT_SYNC`: never blocks on a network
/// filesystem just to compare cache freshness. Symlinks are followed,
/// so editing a config symlink's target changes its fingerprint (the
/// old `AT_SYMLINK_NOFOLLOW` check missed that).
fn statx_no_sync(path: &std::ffi::CStr) -> Option<StatxInfo> {
    let mut stx: libc::statx = unsafe { std::mem::zeroed() };
    let rc = unsafe {
        libc::statx(
            AT_FDCWD,
            path.as_ptr(),
            AT_STATX_DONT_SYNC,
            STATX_MTIME | STATX_INO | STATX_SIZE,
            &mut stx,
        )
    };
    if rc != 0 {
        return None;
    }
    let sec = stx.stx_mtime.tv_sec;
    let nsec = stx.stx_mtime.tv_nsec;
    if sec < 0 || nsec >= 1_000_000_000 {
        return None;
    }
    Some(StatxInfo {
        mtime_ns: sec as u64 * 1_000_000_000 + nsec as u64,
        ino: stx.stx_ino,
        dev_major: stx.stx_dev_major,
        dev_minor: stx.stx_dev_minor,
        size: stx.stx_size,
    })
}

fn statx_path(path: &Path) -> Option<StatxInfo> {
    use std::os::unix::ffi::OsStrExt;
    // Config paths are short; avoid a CString allocation in the common
    // case. A NUL in the path makes statx fail, which the caller
    // treats as "unknown" (no invalidation), as the old code did.
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() < 256 && !bytes.contains(&0) {
        let mut buf = [0u8; 256];
        buf[..bytes.len()].copy_from_slice(bytes);
        let c = unsafe { std::ffi::CStr::from_bytes_with_nul_unchecked(&buf[..bytes.len() + 1]) };
        statx_no_sync(c)
    } else {
        let c = std::ffi::CString::new(bytes).ok()?;
        statx_no_sync(&c)
    }
}

/// Fingerprint of the config file's identity: same file through a
/// different path (relative vs absolute, symlinked directory) keeps
/// the fingerprint; an edit (mtime/size), replacement (inode), a
/// different file, appearance, or removal changes it. An edit that
/// preserves mtime, size, and inode is not detected — that would need
/// hashing the contents, which the config loader does not expose.
/// Never 0, so 0 unambiguously means "no config".
fn config_fingerprint(info: &StatxInfo) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    h = mix(h, info.ino);
    h = mix(h, ((info.dev_major as u64) << 32) | info.dev_minor as u64);
    h = mix(h, info.mtime_ns);
    h = mix(h, info.size);
    if h == 0 { 1 } else { h }
}

/// First existing package database, if any. Used on cold/invalidated
/// loads and at save time; the warm path probes only the recorded one.
fn probe_pkg_db() -> (u8, u64) {
    for (kind, path) in PKG_DBS {
        if let Some(info) = statx_no_sync(path) {
            return (kind, info.mtime_ns);
        }
    }
    (0, 0)
}

#[derive(Clone, Copy, Default)]
struct Header {
    saved_at_ns: u64,
    boot_epoch_ns: i64,
    config_fp: u64,
    pkg_mtime_ns: u64,
    count: usize,
    pkg_kind: u8,
}

fn parse_header(data: &[u8]) -> Option<Header> {
    if data.len() < HEADER_SIZE || &data[0..4] != MAGIC {
        return None;
    }
    if u32::from_le_bytes(data[4..8].try_into().unwrap()) != VERSION {
        return None;
    }
    let count = u32::from_le_bytes(data[40..44].try_into().unwrap()) as usize;
    if count > MAX_RECORDS || HEADER_SIZE + count * INDEX_ENTRY > data.len() {
        return None;
    }
    let pkg_kind = data[44];
    if pkg_kind > 4 {
        return None;
    }
    Some(Header {
        saved_at_ns: u64::from_le_bytes(data[8..16].try_into().unwrap()),
        boot_epoch_ns: i64::from_le_bytes(data[16..24].try_into().unwrap()),
        config_fp: u64::from_le_bytes(data[24..32].try_into().unwrap()),
        pkg_mtime_ns: u64::from_le_bytes(data[32..40].try_into().unwrap()),
        count,
        pkg_kind,
    })
}

fn write_header(out: &mut [u8], header: &Header) {
    debug_assert!(out.len() >= HEADER_SIZE);
    out[0..4].copy_from_slice(MAGIC);
    out[4..8].copy_from_slice(&VERSION.to_le_bytes());
    out[8..16].copy_from_slice(&header.saved_at_ns.to_le_bytes());
    out[16..24].copy_from_slice(&header.boot_epoch_ns.to_le_bytes());
    out[24..32].copy_from_slice(&header.config_fp.to_le_bytes());
    out[32..40].copy_from_slice(&header.pkg_mtime_ns.to_le_bytes());
    out[40..44].copy_from_slice(&(header.count as u32).to_le_bytes());
    out[44] = header.pkg_kind;
}

/// A resolved record inside the retained buffer. All offsets are
/// absolute into `CacheManager::raw`; the value slice was validated as
/// UTF-8 and the metadata structure bounds-checked at resolve time, so
/// hits never re-validate.
#[derive(Clone, Copy)]
struct RecordLoc {
    off: u32,
    len: u32,
    ts: u64,
    value_off: u32,
    value_len: u32,
    /// Offset of the meta_count field; metadata runs to `off + len`.
    meta_off: u32,
}

/// Parse and structurally validate one record. `base` is the record's
/// absolute offset in the retained buffer. Metadata strings are only
/// bounds-checked here, not UTF-8-validated or decoded — that happens
/// in [`decode_meta`] when a caller asks for the variables, matching
/// the old loader's behavior for records nobody needed variables from.
fn parse_record(buf: &[u8], base: usize) -> Option<(RecordLoc, &[u8])> {
    if buf.len() < 16 {
        return None;
    }
    let mut p = 0usize;
    let ts = u64::from_le_bytes(buf[p..p + 8].try_into().ok()?);
    p += 8;
    let id_len = u16::from_le_bytes(buf[p..p + 2].try_into().ok()?) as usize;
    p += 2;
    if p + id_len + 4 > buf.len() {
        return None;
    }
    let id = &buf[p..p + id_len];
    p += id_len;
    let val_len = u32::from_le_bytes(buf[p..p + 4].try_into().ok()?) as usize;
    p += 4;
    if p + val_len + 2 > buf.len() {
        return None;
    }
    // Validate the value once, at resolve time; hits borrow it.
    std::str::from_utf8(&buf[p..p + val_len]).ok()?;
    let value_off = base + p;
    p += val_len;
    let meta_off = base + p;
    let meta_count = u16::from_le_bytes(buf[p..p + 2].try_into().ok()?) as usize;
    p += 2;
    for _ in 0..meta_count {
        if p + 2 > buf.len() {
            return None;
        }
        let k_len = u16::from_le_bytes(buf[p..p + 2].try_into().ok()?) as usize;
        p += 2;
        if p + k_len + 2 > buf.len() {
            return None;
        }
        p += k_len;
        let v_len = u16::from_le_bytes(buf[p..p + 2].try_into().ok()?) as usize;
        p += 2;
        if p + v_len > buf.len() {
            return None;
        }
        p += v_len;
    }
    Some((
        RecordLoc {
            off: base as u32,
            len: buf.len() as u32,
            ts,
            value_off: value_off as u32,
            value_len: val_len as u32,
            meta_off: meta_off as u32,
        },
        id,
    ))
}

/// Decode metadata from a record's meta section (starting at the
/// meta_count field). Only called when variables are actually needed.
fn decode_meta(buf: &[u8]) -> Option<HashMap<String, String>> {
    if buf.len() < 2 {
        return None;
    }
    let meta_count = u16::from_le_bytes(buf[0..2].try_into().ok()?) as usize;
    let mut meta = HashMap::with_capacity(meta_count);
    let mut p = 2usize;
    for _ in 0..meta_count {
        if p + 2 > buf.len() {
            return None;
        }
        let k_len = u16::from_le_bytes(buf[p..p + 2].try_into().ok()?) as usize;
        p += 2;
        if p + k_len + 2 > buf.len() {
            return None;
        }
        let k = std::str::from_utf8(&buf[p..p + k_len]).ok()?.to_string();
        p += k_len;
        let v_len = u16::from_le_bytes(buf[p..p + 2].try_into().ok()?) as usize;
        p += 2;
        if p + v_len > buf.len() {
            return None;
        }
        let v = std::str::from_utf8(&buf[p..p + v_len]).ok()?.to_string();
        p += v_len;
        meta.insert(k, v);
    }
    Some(meta)
}

/// Id bytes of a raw record without full validation, for save-time
/// overlay shadowing. `None` for a corrupt record, which is then
/// preserved verbatim (as unloaded records were before).
fn record_id(buf: &[u8]) -> Option<&[u8]> {
    if buf.len() < 10 {
        return None;
    }
    let id_len = u16::from_le_bytes(buf[8..10].try_into().ok()?) as usize;
    buf.get(10..10 + id_len)
}

struct OverlayEntry {
    id: String,
    ts: u64,
    value: String,
    meta: HashMap<String, String>,
}

impl OverlayEntry {
    fn encoded_len(&self) -> usize {
        let mut len = 8 + 2 + self.id.len() + 4 + self.value.len() + 2;
        for (k, v) in &self.meta {
            len += 2 + k.len() + 2 + v.len();
        }
        len
    }

    fn encode_into(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.ts.to_le_bytes());
        out.extend_from_slice(&(self.id.len() as u16).to_le_bytes());
        out.extend_from_slice(self.id.as_bytes());
        out.extend_from_slice(&(self.value.len() as u32).to_le_bytes());
        out.extend_from_slice(self.value.as_bytes());
        out.extend_from_slice(&(self.meta.len() as u16).to_le_bytes());
        for (k, v) in &self.meta {
            out.extend_from_slice(&(k.len() as u16).to_le_bytes());
            out.extend_from_slice(k.as_bytes());
            out.extend_from_slice(&(v.len() as u16).to_le_bytes());
            out.extend_from_slice(v.as_bytes());
        }
    }
}

/// What a lookup found: a borrowed value plus where its metadata lives.
enum View<'a> {
    Raw(RecordLoc),
    Overlay(&'a OverlayEntry),
}

impl View<'_> {
    fn ts(&self) -> u64 {
        match self {
            View::Raw(loc) => loc.ts,
            View::Overlay(entry) => entry.ts,
        }
    }
}

pub struct CacheManager {
    enabled: bool,
    cache_file: String,
    uid: u32,
    /// Retained cache file bytes. Immutable after load; slots and
    /// save-time record slices point into it.
    raw: Vec<u8>,
    /// Record count in the retained index (0 when `raw` is empty).
    count: usize,
    /// Resolved records parallel to the `wanted_ids` given at load:
    /// `slots[i]` is the record for `wanted_ids[i]`, if it had a valid
    /// one. Callers that know their index pass it back for a hash-free
    /// hit; other callers fall back to an index binary search by id.
    slots: Vec<Option<RecordLoc>>,
    /// Records set during this run, shadowing retained ones by id.
    /// Small (one per collected module); linear scan beats hashing,
    /// and the common warm path has it empty.
    overlay: Vec<OverlayEntry>,
    /// Realtime seconds at construction, for TTL compares.
    now_secs: u64,
    boot_epoch_ns: i64,
    /// Current config fingerprint; `None` when a config path was given
    /// but could not be statx'ed (then nothing is invalidated on its
    /// account and 0 is stored on save, costing one invalidation on
    /// the next run). `Some(0)` means no config.
    config_fp: Option<u64>,
    /// Current package database (kind, mtime_ns) once known: verified
    /// against the header on a warm load, otherwise probed at save
    /// time so a cold run that caches nothing pays no probes.
    pkg: Option<(u8, u64)>,
    dirty: bool,
}

impl CacheManager {
    /// `wanted_ids` are the modules that will be looked up, in the
    /// order the caller will ask for them; their records are resolved
    /// to slots now so hits need no hashing or searching. Metadata is
    /// not decoded at load at all — only when a lookup asks for it.
    pub fn new_for_modules(
        enabled: bool,
        config_path: Option<&Path>,
        wanted_ids: Option<&[String]>,
    ) -> Self {
        let files: &[&Path] = match &config_path {
            Some(path) => std::slice::from_ref(path),
            None => &[],
        };
        Self::new_for_modules_with_files(enabled, files, wanted_ids)
    }

    /// Like [`CacheManager::new_for_modules`], but the config
    /// fingerprint covers several files (main config plus any user
    /// preset files applied on top), so editing or switching a
    /// preset invalidates the cache like editing the config does.
    /// Zero or one file keeps the historical fingerprint values.
    pub fn new_for_modules_with_files(
        enabled: bool,
        config_files: &[&Path],
        wanted_ids: Option<&[String]>,
    ) -> Self {
        if !enabled {
            return Self {
                enabled: false,
                cache_file: String::new(),
                uid: 0,
                raw: Vec::new(),
                count: 0,
                slots: Vec::new(),
                overlay: Vec::new(),
                now_secs: 0,
                boot_epoch_ns: 0,
                config_fp: Some(0),
                pkg: Some((0, 0)),
                dirty: false,
            };
        }

        let uid = unsafe { libc::getuid() };
        let mut cache_file = String::with_capacity(CACHE_DIR.len() + 24);
        cache_file.push_str(CACHE_DIR);
        cache_file.push_str("/cache_");
        push_u64(&mut cache_file, uid as u64);
        cache_file.push_str(".bin");

        let config_fp = match config_files {
            [] => Some(0),
            [path] => statx_path(path).map(|info| config_fingerprint(&info)),
            files => {
                let mut fp = 0x6f6d_6e69_6670_0001_u64; // "omnifp" tag
                let mut ok = true;
                for path in files {
                    match statx_path(path) {
                        Some(info) => fp = mix(fp, config_fingerprint(&info)),
                        None => ok = false,
                    }
                }
                ok.then_some(fp)
            }
        };

        let mut mgr = Self {
            enabled: true,
            cache_file,
            uid,
            raw: Vec::new(),
            count: 0,
            slots: Vec::new(),
            overlay: Vec::new(),
            now_secs: now_secs(),
            boot_epoch_ns: boot_epoch_ns(),
            config_fp,
            pkg: None,
            dirty: false,
        };
        mgr.load(wanted_ids);
        mgr
    }

    fn load(&mut self, wanted_ids: Option<&[String]>) {
        let Some(raw) = read_retained(&self.cache_file) else {
            return;
        };
        let Some(header) = parse_header(&raw) else {
            // Foreign, old-format, or corrupt: ignore it; save will
            // overwrite it if anything gets cached this run.
            return;
        };

        let boot_mismatch = header.boot_epoch_ns != 0
            && self.boot_epoch_ns != 0
            && header.boot_epoch_ns.abs_diff(self.boot_epoch_ns) > BOOT_EPOCH_EPSILON_NS as u64;
        let config_mismatch = self.config_fp.is_some_and(|fp| fp != header.config_fp);
        // A save time in the future means the clock moved backwards
        // since the save; entry timestamps (and TTLs) cannot be
        // trusted. The boot-epoch check catches most clock steps;
        // this covers a stored epoch of 0 (clocks unreadable at save).
        let saved_in_future = header.saved_at_ns / 1_000_000_000 > self.now_secs + 1;
        if boot_mismatch || config_mismatch || saved_in_future {
            let _ = fs::remove_file(&self.cache_file);
            return;
        }

        // Package database: probe only the recorded one. When none was
        // recorded, probe all four so a newly installed manager (the
        // packages-None negative entry's invalidation) is noticed;
        // that is the old behavior on such systems, no regression.
        let pkg = if header.pkg_kind == 0 {
            let found = probe_pkg_db();
            if found.0 != 0 {
                let _ = fs::remove_file(&self.cache_file);
                self.pkg = Some(found);
                return;
            }
            found
        } else {
            let (_, path) = PKG_DBS[(header.pkg_kind - 1) as usize];
            match statx_no_sync(path) {
                Some(info) if info.mtime_ns == header.pkg_mtime_ns => {
                    (header.pkg_kind, header.pkg_mtime_ns)
                }
                _ => {
                    // Changed or disappeared since save.
                    let _ = fs::remove_file(&self.cache_file);
                    return;
                }
            }
        };

        self.raw = raw;
        self.count = header.count;
        self.pkg = Some(pkg);
        if let Some(wanted) = wanted_ids {
            self.slots = wanted.iter().map(|id| self.find_record(id)).collect();
        }
    }

    /// Binary-search the retained index for `id`, verifying the record
    /// id (hash collisions and duplicate index entries scan the
    /// equal-hash run). Used at load to resolve slots, and as the
    /// fallback for lookups without a slot.
    fn find_record(&self, id: &str) -> Option<RecordLoc> {
        if self.count == 0 {
            return None;
        }
        let index = &self.raw[HEADER_SIZE..HEADER_SIZE + self.count * INDEX_ENTRY];
        let hash = fnv1a_64(id.as_bytes());
        let mut lo = 0usize;
        let mut hi = self.count;
        let mut hit = None;
        while lo < hi {
            let mid = (lo + hi) / 2;
            let h = u64::from_le_bytes(index[mid * 16..mid * 16 + 8].try_into().unwrap());
            match h.cmp(&hash) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => {
                    hit = Some(mid);
                    break;
                }
            }
        }
        let hit = hit?;
        // Expand to the full equal-hash run.
        let mut start = hit;
        while start > 0
            && u64::from_le_bytes(
                index[(start - 1) * 16..(start - 1) * 16 + 8]
                    .try_into()
                    .unwrap(),
            ) == hash
        {
            start -= 1;
        }
        let mut end = hit + 1;
        while end < self.count
            && u64::from_le_bytes(index[end * 16..end * 16 + 8].try_into().unwrap()) == hash
        {
            end += 1;
        }
        for i in start..end {
            let base = i * INDEX_ENTRY;
            let off = u32::from_le_bytes(index[base + 8..base + 12].try_into().unwrap()) as usize;
            let len = u32::from_le_bytes(index[base + 12..base + 16].try_into().unwrap()) as usize;
            if len > 1024 * 1024 {
                continue;
            }
            let Some(record) = self.raw.get(off..off + len) else {
                continue;
            };
            if let Some((loc, rec_id)) = parse_record(record, off)
                && rec_id == id.as_bytes()
            {
                return Some(loc);
            }
        }
        None
    }

    fn view(&self, slot: Option<usize>, module_id: &str) -> Option<View<'_>> {
        if !self.enabled {
            return None;
        }
        // Overlay shadows retained records (a module collected this
        // run, including a duplicate listing later in the run).
        if let Some(entry) = self.overlay.iter().find(|e| e.id == module_id) {
            return Some(View::Overlay(entry));
        }
        if let Some(i) = slot
            && let Some(resolved) = self.slots.get(i)
        {
            let loc = (*resolved)?;
            // The slot was resolved for this id at load;
            // verify cheaply so a mismatched slot/id pair
            // falls back to a by-id search instead of
            // serving another module's record.
            let rec = &self.raw[loc.off as usize..(loc.off + loc.len) as usize];
            if record_id(rec) == Some(module_id.as_bytes()) {
                return Some(View::Raw(loc));
            }
        }
        self.find_record(module_id).map(View::Raw)
    }

    fn fresh(&self, ts: u64, ttl_secs: Option<u64>) -> bool {
        ttl_secs.is_none_or(|ttl| self.now_secs.saturating_sub(ts) <= ttl)
    }

    fn view_value<'a>(&'a self, view: &View<'a>) -> &'a str {
        match view {
            View::Raw(loc) => {
                let bytes =
                    &self.raw[loc.value_off as usize..(loc.value_off + loc.value_len) as usize];
                // Validated as UTF-8 in parse_record; `raw` is
                // immutable after load, so this cannot fail.
                unsafe { std::str::from_utf8_unchecked(bytes) }
            }
            View::Overlay(entry) => &entry.value,
        }
    }

    /// Borrowed display value for a hit, with no allocation or copy.
    /// `None` on a miss, a negative entry, or an expired TTL. `slot`
    /// must be the module's index in the `wanted_ids` given at load
    /// (or `None` for a by-id search); a slot resolved to no record
    /// is trusted as a miss for that module.
    pub fn get_value_at(
        &self,
        slot: Option<usize>,
        module_id: &str,
        ttl_secs: Option<u64>,
    ) -> Option<&str> {
        let view = self.view(slot, module_id)?;
        if !self.fresh(view.ts(), ttl_secs) {
            return None;
        }
        let value = self.view_value(&view);
        if value.is_empty() {
            None // negative entry
        } else {
            Some(value)
        }
    }

    /// Full record with decoded metadata. Use only when a `[format]`
    /// template (or the `os` distro id) needs the raw variables;
    /// metadata decoding and the value copy happen here, not at load.
    pub fn get_at(
        &self,
        slot: Option<usize>,
        module_id: &str,
        ttl_secs: Option<u64>,
    ) -> Option<(String, HashMap<String, String>)> {
        let view = self.view(slot, module_id)?;
        if !self.fresh(view.ts(), ttl_secs) {
            return None;
        }
        let value = self.view_value(&view);
        if value.is_empty() {
            return None; // negative entry
        }
        let meta = match &view {
            View::Raw(loc) => {
                decode_meta(&self.raw[loc.meta_off as usize..(loc.off + loc.len) as usize])?
            }
            View::Overlay(entry) => entry.meta.clone(),
        };
        Some((value.to_string(), meta))
    }

    /// Age in seconds of the record for `module_id`, positive or
    /// negative, or `None` when there is no record. Used by the
    /// network stale-while-revalidate plan and its `#neg`/`#try`
    /// marker records (synthetic ids like `publicip#neg`, stored as
    /// ordinary negative entries; older binaries preserve and ignore
    /// them, so the format stays v3).
    pub fn entry_age_at(&self, slot: Option<usize>, module_id: &str) -> Option<u64> {
        let view = self.view(slot, module_id)?;
        Some(self.now_secs.saturating_sub(view.ts()))
    }

    /// Positive value regardless of age, with its age: the stale
    /// half of stale-while-revalidate. Negative entries are `None`.
    pub fn get_value_any_age_at(
        &self,
        slot: Option<usize>,
        module_id: &str,
    ) -> Option<(&str, u64)> {
        let view = self.view(slot, module_id)?;
        let value = self.view_value(&view);
        if value.is_empty() {
            None
        } else {
            Some((value, self.now_secs.saturating_sub(view.ts())))
        }
    }

    /// `get_value_any_age_at` with decoded metadata, for `[format]`.
    pub fn get_full_any_age_at(
        &self,
        slot: Option<usize>,
        module_id: &str,
    ) -> Option<(String, HashMap<String, String>, u64)> {
        let view = self.view(slot, module_id)?;
        let value = self.view_value(&view);
        if value.is_empty() {
            return None;
        }
        let meta = match &view {
            View::Raw(loc) => {
                decode_meta(&self.raw[loc.meta_off as usize..(loc.off + loc.len) as usize])?
            }
            View::Overlay(entry) => entry.meta.clone(),
        };
        Some((
            value.to_string(),
            meta,
            self.now_secs.saturating_sub(view.ts()),
        ))
    }

    pub fn set(&mut self, module_id: &str, value: String, raw_data: HashMap<String, String>) {
        if !self.enabled || value.is_empty() {
            return;
        }
        self.upsert(OverlayEntry {
            id: module_id.to_string(),
            ts: now_secs(),
            value,
            meta: raw_data,
        });
    }

    /// Record that a module was unavailable, as an entry with an empty
    /// value. Lets expensive presence scans be skipped for a short TTL
    /// instead of repeating on every run. Package installs still
    /// invalidate the whole cache via the package-db check, and
    /// `--no-cache` bypasses it entirely.
    pub fn set_negative(&mut self, module_id: &str) {
        if !self.enabled {
            return;
        }
        self.upsert(OverlayEntry {
            id: module_id.to_string(),
            ts: now_secs(),
            value: String::new(),
            meta: HashMap::new(),
        });
    }

    /// Like `set`, with an explicit record timestamp. The background
    /// network refresh stamps the start of its collect so merge-save
    /// never lets slower, older data overwrite a fresher record.
    pub fn set_at(
        &mut self,
        module_id: &str,
        value: String,
        raw_data: HashMap<String, String>,
        ts_secs: u64,
    ) {
        if !self.enabled || value.is_empty() {
            return;
        }
        self.upsert(OverlayEntry {
            id: module_id.to_string(),
            ts: ts_secs,
            value,
            meta: raw_data,
        });
    }

    /// Clear a negative/marker entry: an empty record at ts 0 is
    /// never fresh, and merge-save propagates the clearing.
    pub fn clear_negative(&mut self, module_id: &str) {
        if !self.enabled {
            return;
        }
        self.upsert(OverlayEntry {
            id: module_id.to_string(),
            ts: 0,
            value: String::new(),
            meta: HashMap::new(),
        });
    }

    fn upsert(&mut self, entry: OverlayEntry) {
        if let Some(existing) = self.overlay.iter_mut().find(|e| e.id == entry.id) {
            *existing = entry;
        } else {
            self.overlay.push(entry);
        }
        self.dirty = true;
    }

    pub fn negative_fresh_at(&self, slot: Option<usize>, module_id: &str, ttl_secs: u64) -> bool {
        let Some(view) = self.view(slot, module_id) else {
            return false;
        };
        self.view_value(&view).is_empty() && self.fresh(view.ts(), Some(ttl_secs))
    }

    /// Save with merge under a non-blocking flock.
    ///
    /// The background network refresh holds its snapshot for over a
    /// second; writing the whole file from that snapshot would erase
    /// records a foreground run saved meanwhile (and vice versa).
    /// So a dirty save re-reads the current file under the lock and
    /// merges: base records survive verbatim, overlay records win
    /// per id unless the base record is newer. If the lock is held,
    /// the foreground skips the save entirely — output and the
    /// sub-millisecond budget matter more than this run's records,
    /// and the next run re-collects. A base saved under a different
    /// boot/config identity is never overwritten.
    pub fn save(&mut self) {
        self.save_inner(false);
    }

    /// `save` for the detached refresh process: it has time, so it
    /// retries the lock briefly instead of dropping its result.
    pub fn save_retry(&mut self) {
        self.save_inner(true);
    }

    fn save_inner(&mut self, retry: bool) {
        if !self.enabled || !self.dirty {
            return;
        }
        let Some(_lock) = self.acquire_save_lock(retry) else {
            return;
        };
        // Re-read the current file: it may be newer than our load.
        let current = read_retained(&self.cache_file);
        let (base_raw, base_count, base_pkg) = match current.as_deref().map(parse_header) {
            Some(Some(header)) => {
                let boot_mismatch = header.boot_epoch_ns != 0
                    && self.boot_epoch_ns != 0
                    && header.boot_epoch_ns.abs_diff(self.boot_epoch_ns)
                        > BOOT_EPOCH_EPSILON_NS as u64;
                let config_mismatch = self.config_fp.is_some_and(|fp| fp != header.config_fp);
                if boot_mismatch || config_mismatch {
                    // Another identity owns the file now; our overlay
                    // was collected under the old one. Drop it.
                    self.dirty = false;
                    return;
                }
                (
                    current.unwrap(),
                    header.count,
                    Some((header.pkg_kind, header.pkg_mtime_ns)),
                )
            }
            // Absent or foreign/corrupt: merge onto our retained
            // snapshot, exactly the old behavior.
            _ => (self.raw.clone(), self.count, None),
        };
        let (pkg_kind, pkg_mtime_ns) = match (base_pkg, self.pkg) {
            (Some(base), Some(ours)) if base.1 >= ours.1 => base,
            (Some(base), None) => base,
            (_, Some(ours)) => ours,
            (None, None) => {
                let pkg = probe_pkg_db();
                self.pkg = Some(pkg);
                pkg
            }
        };

        enum Src {
            Raw(u32, u32),
            Overlay(usize),
        }
        let mut records: Vec<(u64, usize, Src)> =
            Vec::with_capacity(base_count + self.overlay.len());
        let mut overlay_used = vec![false; self.overlay.len()];
        if base_count > 0 {
            let index = &base_raw[HEADER_SIZE..HEADER_SIZE + base_count * INDEX_ENTRY];
            for chunk in index.as_chunks::<INDEX_ENTRY>().0 {
                let hash = u64::from_le_bytes(chunk[0..8].try_into().unwrap());
                let off = u32::from_le_bytes(chunk[8..12].try_into().unwrap());
                let len = u32::from_le_bytes(chunk[12..16].try_into().unwrap());
                let Some(record) = base_raw.get(off as usize..off as usize + len as usize) else {
                    continue;
                };
                if let Some(id) = record_id(record)
                    && let Some(i) = self.overlay.iter().position(|e| e.id.as_bytes() == id)
                {
                    // Newer base record wins over our overlay;
                    // otherwise the overlay shadows it.
                    let base_ts = u64::from_le_bytes(record[0..8].try_into().unwrap());
                    if base_ts > self.overlay[i].ts {
                        overlay_used[i] = true;
                        records.push((hash, len as usize, Src::Raw(off, len)));
                    }
                    continue;
                }
                records.push((hash, len as usize, Src::Raw(off, len)));
            }
        }
        for (i, entry) in self.overlay.iter().enumerate() {
            if !overlay_used[i] {
                records.push((
                    fnv1a_64(entry.id.as_bytes()),
                    entry.encoded_len(),
                    Src::Overlay(i),
                ));
            }
        }
        records.sort_unstable_by_key(|r| r.0);

        let count = records.len();
        let data_start = HEADER_SIZE + count * INDEX_ENTRY;
        let total = data_start + records.iter().map(|r| r.1).sum::<usize>();
        let mut out = Vec::with_capacity(total);
        out.resize(data_start, 0);
        write_header(
            &mut out,
            &Header {
                saved_at_ns: now_ns(),
                boot_epoch_ns: self.boot_epoch_ns,
                config_fp: self.config_fp.unwrap_or(0),
                pkg_mtime_ns,
                count,
                pkg_kind,
            },
        );
        for (i, (hash, len, src)) in records.iter().enumerate() {
            let off = out.len();
            match src {
                Src::Raw(raw_off, raw_len) => {
                    out.extend_from_slice(
                        &base_raw[*raw_off as usize..(*raw_off + *raw_len) as usize],
                    );
                }
                Src::Overlay(entry) => self.overlay[*entry].encode_into(&mut out),
            }
            debug_assert_eq!(out.len() - off, *len);
            let idx = HEADER_SIZE + i * INDEX_ENTRY;
            out[idx..idx + 8].copy_from_slice(&hash.to_le_bytes());
            out[idx + 8..idx + 12].copy_from_slice(&(off as u32).to_le_bytes());
            out[idx + 12..idx + 16].copy_from_slice(&(*len as u32).to_le_bytes());
        }

        // Write to a per-process tmp file and rename over the cache,
        // still under the lock. O_EXCL (create_new) so a pre-planted
        // symlink or stale tmp is never followed/truncated; the cache
        // directory is only created when the open proves it missing.
        let mut tmp_path = String::with_capacity(self.cache_file.len() + 16);
        tmp_path.push_str(&self.cache_file);
        tmp_path.push_str(".tmp.");
        push_u64(&mut tmp_path, unsafe { libc::getpid() } as u64);

        let mut attempt = 0;
        let file = loop {
            attempt += 1;
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp_path)
            {
                Ok(file) => break Some(file),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 3 => {
                    let _ = fs::remove_file(&tmp_path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && attempt < 3 => {
                    let _ = fs::create_dir_all(CACHE_DIR);
                }
                Err(_) => break None,
            }
        };
        if let Some(mut file) = file {
            if file.write_all(&out).is_ok() {
                drop(file);
                if fs::rename(&tmp_path, &self.cache_file).is_ok() {
                    self.dirty = false;
                } else {
                    let _ = fs::remove_file(&tmp_path);
                }
            } else {
                drop(file);
                let _ = fs::remove_file(&tmp_path);
            }
        }
    }

    /// Non-blocking flock on `cache_<uid>.lock` next to the cache
    /// file. The lock file is never unlinked (unlinking a lock file
    /// another process holds breaks mutual exclusion). Foreground
    /// saves try once; the refresh process retries briefly.
    fn acquire_save_lock(&self, retry: bool) -> Option<File> {
        let mut path = String::with_capacity(self.cache_file.len() + 2);
        path.push_str(
            self.cache_file
                .strip_suffix(".bin")
                .unwrap_or(&self.cache_file),
        );
        path.push_str(".lock");
        for attempt in 0..50 {
            match OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&path)
            {
                Ok(file) => {
                    use std::os::unix::io::AsRawFd;
                    let rc =
                        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
                    if rc == 0 {
                        return Some(file);
                    }
                    if !retry {
                        return None;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && attempt == 0 => {
                    let _ = fs::create_dir_all(CACHE_DIR);
                    continue;
                }
                Err(_) => return None,
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        None
    }

    #[allow(dead_code)] // Reserved for a future cache-clear CLI option.
    pub fn clear() -> bool {
        let uid = unsafe { libc::getuid() };
        let path = format!("{CACHE_DIR}/cache_{uid}.bin");
        let txt_path = format!("{CACHE_DIR}/cache_{uid}.txt");
        let _ = fs::remove_file(txt_path);
        match fs::remove_file(path) {
            Ok(_) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            Err(_) => false,
        }
    }

    /// Warn once per boot about each explicitly requested module that
    /// is unavailable. The seen-set lives in a small file named by uid
    /// and boot epoch (a clock step or reboot starts a fresh set, as
    /// the boot_id-named file did across reboots); it is read with a
    /// single stack-buffered read, no allocation, and appended with a
    /// single write. Warnings print only when the file could be
    /// opened for append, as before.
    pub fn warn_unavailable(&self, modules: &[&str]) {
        if !self.enabled || modules.is_empty() {
            return;
        }
        // "/dev/shm/omnifetch/warn_<uid>_<boot_epoch_secs>.txt"
        let mut path = [0u8; 96];
        let mut len = 0usize;
        let mut push = |bytes: &[u8]| {
            path[len..len + bytes.len()].copy_from_slice(bytes);
            len += bytes.len();
        };
        push(CACHE_DIR.as_bytes());
        push(b"/warn_");
        let mut num = [0u8; 24];
        push(u64_to_ascii(self.uid as u64, &mut num).as_bytes());
        push(b"_");
        let epoch_secs = (self.boot_epoch_ns / 1_000_000_000).max(0) as u64;
        push(u64_to_ascii(epoch_secs, &mut num).as_bytes());
        push(b".txt");
        let c_path = unsafe { std::ffi::CStr::from_bytes_with_nul_unchecked(&path[..len + 1]) };

        let mut buf = std::mem::MaybeUninit::<[u8; 4096]>::uninit();
        let seen: &[u8] = crate::utils::read_small_file_uninit(c_path, &mut buf).unwrap_or(&[]);
        let new_warnings: Vec<&str> = modules
            .iter()
            .copied()
            .filter(|id| {
                !seen
                    .split(|&b| b == b'\n')
                    .any(|line| line == id.as_bytes())
            })
            .collect();
        if new_warnings.is_empty() {
            return;
        }

        let open_append = |c_path: &std::ffi::CStr| {
            let fd = unsafe {
                libc::open(
                    c_path.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_APPEND
                        | libc::O_CLOEXEC
                        | libc::O_NOFOLLOW,
                    0o600,
                )
            };
            if fd >= 0 {
                Some(unsafe { File::from_raw_fd(fd) })
            } else {
                None
            }
        };
        use std::os::unix::io::FromRawFd;
        let mut file = match open_append(c_path) {
            Some(file) => file,
            None if std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound => {
                let _ = fs::create_dir_all(CACHE_DIR);
                match open_append(c_path) {
                    Some(file) => file,
                    None => return,
                }
            }
            None => return,
        };
        let mut append = String::new();
        for mod_id in new_warnings {
            eprintln!(
                "\x1b[33mWarning:\x1b[0m module '{}' unavailable on this system",
                mod_id
            );
            append.push_str(mod_id);
            append.push('\n');
        }
        let _ = file.write_all(append.as_bytes());
    }
}

/// Read the whole cache file into a retained buffer: one `read` in
/// the common case (a short read on a regular file is EOF), growing
/// only if the buffer fills exactly. No `fstat` for the size. Files
/// over the cap are rejected rather than retained.
/// Claim the per-module background-refresh lock: an flock on
/// `refresh_<uid>_<id>.lock`, held across fork+exec by the detached
/// refresh process (the fd is deliberately opened without O_CLOEXEC
/// and its number passed in argv). Returns the raw fd, or `None`
/// when a refresh is already running or the lock cannot be taken —
/// the caller then simply skips spawning. The kernel releases the
/// lock on any process exit, so stale locks do not exist.
pub fn claim_refresh_lock(module_id: &str) -> Option<i32> {
    let uid = unsafe { libc::getuid() };
    let mut path = String::with_capacity(CACHE_DIR.len() + 32);
    path.push_str(CACHE_DIR);
    path.push_str("/refresh_");
    push_u64(&mut path, uid as u64);
    path.push('_');
    path.push_str(module_id);
    path.push_str(".lock\0");
    for attempt in 0..2 {
        let fd = unsafe {
            libc::open(
                path.as_ptr() as *const libc::c_char,
                libc::O_RDWR | libc::O_CREAT | libc::O_NOFOLLOW,
                0o600,
            )
        };
        if fd < 0 {
            if attempt == 0
                && std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound
            {
                let _ = fs::create_dir_all(CACHE_DIR);
                continue;
            }
            return None;
        }
        if unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            unsafe { libc::close(fd) };
            return None;
        }
        return Some(fd);
    }
    None
}

fn read_retained(path: &str) -> Option<Vec<u8>> {
    // O_NOFOLLOW: a planted symlink is not our cache. O_NONBLOCK: a
    // planted FIFO must not block the run (regular files ignore it).
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let mut buf = Vec::with_capacity(8192);
    loop {
        if buf.len() == buf.capacity() {
            if buf.capacity() >= MAX_BUFFERED_CACHE {
                // Full at the cap: one more byte means oversized.
                let mut extra = [0u8; 1];
                return match file.read(&mut extra) {
                    Ok(0) => Some(buf),
                    _ => None,
                };
            }
            buf.reserve(buf.capacity().min(MAX_BUFFERED_CACHE - buf.capacity()));
        }
        let spare = buf.spare_capacity_mut();
        // SAFETY: `spare` is uninitialized capacity; read fills the
        // first `n` bytes, which are then marked initialized.
        let slice =
            unsafe { std::slice::from_raw_parts_mut(spare.as_mut_ptr() as *mut u8, spare.len()) };
        match file.read(slice) {
            Ok(0) => return Some(buf),
            Ok(n) => {
                let filled = n == slice.len();
                unsafe { buf.set_len(buf.len() + n) };
                if !filled {
                    return Some(buf);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
}

fn push_u64(out: &mut String, mut value: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    // SAFETY: buf[i..] contains only ASCII digits.
    out.push_str(unsafe { std::str::from_utf8_unchecked(&buf[i..]) });
}

fn u64_to_ascii(mut value: u64, buf: &mut [u8; 24]) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    // SAFETY: buf[i..] contains only ASCII digits.
    unsafe { std::str::from_utf8_unchecked(&buf[i..]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestEntry<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

    fn build_file(entries: &[TestEntry<'_>], header: &Header) -> Vec<u8> {
        let mut records: Vec<(u64, Vec<u8>)> = entries
            .iter()
            .map(|(id, value, meta)| {
                let entry = OverlayEntry {
                    id: id.to_string(),
                    ts: 1_700_000_000,
                    value: value.to_string(),
                    meta: meta
                        .iter()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect(),
                };
                let mut rec = Vec::with_capacity(entry.encoded_len());
                entry.encode_into(&mut rec);
                assert_eq!(rec.len(), entry.encoded_len());
                (fnv1a_64(id.as_bytes()), rec)
            })
            .collect();
        records.sort_unstable_by_key(|r| r.0);
        let count = records.len();
        let mut out = vec![0u8; HEADER_SIZE + count * INDEX_ENTRY];
        write_header(&mut out, &Header { count, ..*header });
        for (i, (hash, rec)) in records.iter().enumerate() {
            let off = out.len();
            out.extend_from_slice(rec);
            let idx = HEADER_SIZE + i * INDEX_ENTRY;
            out[idx..idx + 8].copy_from_slice(&hash.to_le_bytes());
            out[idx + 8..idx + 12].copy_from_slice(&(off as u32).to_le_bytes());
            out[idx + 12..idx + 16].copy_from_slice(&(rec.len() as u32).to_le_bytes());
        }
        out
    }

    fn manager_with(raw: Vec<u8>, wanted: &[&str]) -> CacheManager {
        let header = parse_header(&raw).expect("valid header");
        let mut mgr = CacheManager {
            enabled: true,
            cache_file: String::new(),
            uid: 0,
            raw,
            count: header.count,
            slots: Vec::new(),
            overlay: Vec::new(),
            now_secs: 1_700_000_030,
            boot_epoch_ns: 0,
            config_fp: Some(0),
            pkg: Some((0, 0)),
            dirty: false,
        };
        mgr.slots = wanted.iter().map(|id| mgr.find_record(id)).collect();
        mgr
    }

    #[test]
    fn header_roundtrip_and_rejects_old_versions() {
        let header = Header {
            saved_at_ns: 123,
            boot_epoch_ns: -456,
            config_fp: 789,
            pkg_mtime_ns: 1011,
            count: 0,
            pkg_kind: 2,
        };
        let raw = build_file(&[], &header);
        let parsed = parse_header(&raw).unwrap();
        assert_eq!(parsed.saved_at_ns, 123);
        assert_eq!(parsed.boot_epoch_ns, -456);
        assert_eq!(parsed.config_fp, 789);
        assert_eq!(parsed.pkg_mtime_ns, 1011);
        assert_eq!(parsed.pkg_kind, 2);

        let mut v2 = raw.clone();
        v2[4..8].copy_from_slice(&2u32.to_le_bytes());
        assert!(parse_header(&v2).is_none(), "v2 cache must be ignored");
        let mut bad_kind = raw;
        bad_kind[44] = 9;
        assert!(parse_header(&bad_kind).is_none());
    }

    #[test]
    fn slots_borrow_values_and_decode_meta_lazily() {
        let raw = build_file(
            &[
                ("os", "Ubuntu", &[("id", "ubuntu"), ("name", "Ubuntu")]),
                ("gpu", "", &[]), // negative entry
                ("kernel", "6.8", &[]),
            ],
            &Header::default(),
        );
        let mgr = manager_with(raw, &["kernel", "os", "gpu", "missing"]);
        assert_eq!(mgr.get_value_at(Some(0), "kernel", None), Some("6.8"));
        assert_eq!(mgr.get_value_at(Some(1), "os", None), Some("Ubuntu"));
        assert_eq!(mgr.get_value_at(Some(2), "gpu", None), None);
        assert!(mgr.negative_fresh_at(Some(2), "gpu", 60));
        assert!(!mgr.negative_fresh_at(Some(2), "gpu", 10), "ts is 30s old");
        assert_eq!(mgr.get_value_at(Some(3), "missing", None), None);
        // TTL: entries are 30 seconds old at the manager's clock.
        assert_eq!(mgr.get_value_at(Some(0), "kernel", Some(10)), None);
        assert_eq!(mgr.get_value_at(Some(0), "kernel", Some(900)), Some("6.8"));
        // Metadata decodes on demand.
        let (value, meta) = mgr.get_at(Some(1), "os", None).unwrap();
        assert_eq!(value, "Ubuntu");
        assert_eq!(meta.get("id").map(String::as_str), Some("ubuntu"));
        // By-id fallback without a slot, and a mismatched slot.
        assert_eq!(mgr.get_value_at(None, "kernel", None), Some("6.8"));
        assert_eq!(mgr.get_value_at(Some(0), "os", None), Some("Ubuntu"));
    }

    #[test]
    fn overlay_shadows_retained_and_negative() {
        let raw = build_file(&[("gpu", "", &[]), ("os", "Old", &[])], &Header::default());
        let mut mgr = manager_with(raw, &["gpu", "os"]);
        assert!(mgr.negative_fresh_at(Some(0), "gpu", 60));
        let mut meta = HashMap::new();
        meta.insert("id".to_string(), "new".to_string());
        mgr.set("os", "New".to_string(), meta);
        assert_eq!(mgr.get_value_at(Some(1), "os", None), Some("New"));
        // A positive set replaces a negative entry and vice versa.
        mgr.set("gpu", "RTX".to_string(), HashMap::new());
        assert_eq!(mgr.get_value_at(Some(0), "gpu", None), Some("RTX"));
        assert!(!mgr.negative_fresh_at(Some(0), "gpu", 60));
        mgr.set_negative("gpu");
        assert_eq!(mgr.get_value_at(Some(0), "gpu", None), None);
        assert!(mgr.negative_fresh_at(Some(0), "gpu", 60));
        // Empty positive values are rejected, as before.
        mgr.set("os", String::new(), HashMap::new());
        assert_eq!(mgr.get_value_at(Some(1), "os", None), Some("New"));
    }

    #[test]
    fn corrupt_records_are_misses_not_panics() {
        let mut raw = build_file(&[("os", "Ubuntu", &[("id", "ubuntu")])], &Header::default());
        // Truncate the record in the index.
        let idx = HEADER_SIZE;
        raw[idx + 12..idx + 16].copy_from_slice(&5u32.to_le_bytes());
        let mgr = manager_with(raw, &["os"]);
        assert_eq!(mgr.get_value_at(Some(0), "os", None), None);

        // Index pointing outside the buffer.
        let mut raw = build_file(&[("os", "Ubuntu", &[])], &Header::default());
        raw[idx + 8..idx + 12].copy_from_slice(&999_999u32.to_le_bytes());
        let mgr = manager_with(raw, &["os"]);
        assert_eq!(mgr.get_value_at(Some(0), "os", None), None);
    }

    #[test]
    fn config_fingerprint_distinguishes_identity() {
        let base = StatxInfo {
            mtime_ns: 10,
            ino: 20,
            dev_major: 1,
            dev_minor: 2,
            size: 30,
        };
        let fp = config_fingerprint(&base);
        assert_ne!(fp, 0);
        assert_eq!(fp, config_fingerprint(&base));
        for changed in [
            StatxInfo {
                mtime_ns: 11,
                ..base
            },
            StatxInfo { ino: 21, ..base },
            StatxInfo { size: 31, ..base },
            StatxInfo {
                dev_minor: 3,
                ..base
            },
        ] {
            assert_ne!(fp, config_fingerprint(&changed));
        }
    }

    #[test]
    fn stale_values_and_markers() {
        // Entries are 30 s old at the manager clock.
        let raw = build_file(
            &[
                ("weather", "+20C", &[("weather", "+20C")]),
                ("weather#neg", "", &[]),
            ],
            &Header::default(),
        );
        let mut mgr = manager_with(raw, &["weather"]);
        // TTL view hides it, any-age view serves it as stale.
        assert_eq!(mgr.get_value_at(Some(0), "weather", Some(10)), None);
        assert_eq!(
            mgr.get_value_any_age_at(Some(0), "weather"),
            Some(("+20C", 30))
        );
        let (value, meta, age) = mgr.get_full_any_age_at(Some(0), "weather").unwrap();
        assert_eq!((value.as_str(), age), ("+20C", 30));
        assert_eq!(meta.get("weather").map(String::as_str), Some("+20C"));
        // Markers are ordinary negative records under synthetic ids,
        // looked up by id (slot None).
        assert_eq!(mgr.entry_age_at(None, "weather#neg"), Some(30));
        assert_eq!(mgr.entry_age_at(None, "weather#try"), None);
        assert_eq!(mgr.get_value_any_age_at(None, "weather#neg"), None);
        // Clearing a marker makes it never fresh.
        mgr.clear_negative("weather#neg");
        assert!(!mgr.negative_fresh_at(None, "weather#neg", 60));
        assert!(mgr.entry_age_at(None, "weather#neg").unwrap() > 1_000_000);
    }

    #[test]
    fn merge_save_preserves_concurrent_records() {
        // Two managers over the same file: the second (background
        // refresh) saves after the first; neither may erase the
        // other's records, and a newer base record beats an older
        // overlay record for the same id.
        let dir = std::env::temp_dir().join(format!("omnifetch-merge-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let file = dir.join("cache_0.bin");
        let _ = fs::remove_file(&file);
        let _ = fs::remove_file(dir.join("cache_0.lock"));

        let header = Header {
            saved_at_ns: 1_700_000_000_000_000_000,
            ..Header::default()
        };
        let raw = build_file(&[("os", "Void", &[]), ("weather", "old", &[])], &header);
        fs::write(&file, &raw).unwrap();

        // Foreground run: updates os, saves.
        let mut fg = manager_with(raw.clone(), &["os"]);
        fg.cache_file = file.to_string_lossy().into_owned();
        fg.now_secs = 1_700_000_100;
        fg.set_at("os", "Void2".to_string(), HashMap::new(), 1_700_000_100);
        fg.save();

        // Background refresh with the pre-foreground snapshot:
        // updates weather with an older timestamp than fg's os.
        let mut bg = manager_with(raw, &["weather"]);
        bg.cache_file = file.to_string_lossy().into_owned();
        bg.now_secs = 1_700_000_100;
        bg.set_at("weather", "new".to_string(), HashMap::new(), 1_700_000_090);
        bg.set_negative("weather#neg");
        bg.save_retry();

        let merged = read_retained(&file.to_string_lossy()).unwrap();
        let mgr = manager_with(merged, &["os", "weather"]);
        assert_eq!(mgr.get_value_at(Some(0), "os", None), Some("Void2"));
        assert_eq!(mgr.get_value_at(Some(1), "weather", None), Some("new"));
        assert!(mgr.negative_fresh_at(None, "weather#neg", 10_000));
        let _ = fs::remove_dir_all(&dir);
    }
}
