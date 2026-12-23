//! Detached background refresh for the network modules
//! (stale-while-revalidate).
//!
//! A normal `--network` run never waits for the network when a cached
//! value exists, however old: it prints the stale value and spawns
//! this refresh so the *next* run is fresh. The refresh is a fresh
//! exec of the same binary (`--__refresh-network`), detached with
//! `setsid` and stdio redirected to `/dev/null`, so closing the
//! terminal neither kills it nor keeps a stdout pipe open. Per-module
//! flock fds claimed by the parent are inherited across the exec and
//! held until the refresh exits, which is what stops a burst of
//! shell startups from spawning a burst of refreshes.
//!
//! Fork-continue (collecting in the child without exec) is
//! deliberately not used: the parent is multithreaded until the
//! prefetch joins, and the bump allocator / `OnceLock` snapshots /
//! stdio state are not safe to inherit. The parent spawns only after
//! every worker has joined, and the child touches nothing but
//! async-signal-safe calls before `execve`.

use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::cache::CacheManager;
use crate::config::Config;
use crate::modules::network::{publicip, weather};

pub const REFRESH_FLAG: &str = "--__refresh-network";

/// Bit positions in the refresh mask, shared with `main`.
pub fn module_bit(id: &str) -> u8 {
    match id {
        "publicip" => 1,
        "weather" => 2,
        _ => 0,
    }
}

fn marker(id: &str, kind: &str) -> &'static str {
    match (id, kind) {
        ("publicip", "neg") => "publicip#neg",
        ("publicip", "try") => "publicip#try",
        ("weather", "neg") => "weather#neg",
        ("weather", "try") => "weather#try",
        _ => "",
    }
}

pub fn negative_marker(id: &str) -> &'static str {
    marker(id, "neg")
}

pub fn attempt_marker(id: &str) -> &'static str {
    marker(id, "try")
}

unsafe extern "C" {
    static mut environ: *mut *mut libc::c_char;
}

/// Spawn the detached refresh for the modules in `mask`. `lock_fds`
/// are the claimed per-module flock fds (parallel to the set bits,
/// in publicip/weather order); the child inherits them, the parent
/// closes its copies after the fork. `preset_files` are the user
/// preset files the foreground applied on top of the config, in
/// application order: the refresh replays them so it collects with
/// the same effective settings (weather location/format/unit,
/// endpoints, cache on/off) and computes the same cache
/// fingerprint as the foreground — without them it would fetch the
/// main config's weather and thrash the fingerprint. Best-effort:
/// any failure just means the next run tries again after the
/// attempt marker expires.
pub fn spawn_detached(
    mask: u8,
    config_path: Option<&Path>,
    preset_files: &[PathBuf],
    timeout_ms: u64,
    lock_fds: &[i32],
) {
    let mut modules = String::new();
    for id in ["publicip", "weather"] {
        if mask & module_bit(id) != 0 {
            if !modules.is_empty() {
                modules.push(',');
            }
            modules.push_str(id);
        }
    }
    if modules.is_empty() {
        return;
    }
    let fds = lock_fds
        .iter()
        .map(|fd| fd.to_string())
        .collect::<Vec<_>>()
        .join(",");
    // Prepare every CString before the fork; the child must not
    // allocate.
    let mut args: Vec<CString> = vec![
        CString::new("omnifetch").unwrap(),
        CString::new(REFRESH_FLAG).unwrap(),
        CString::new("--modules").unwrap(),
        CString::new(modules).unwrap(),
        CString::new("--deadline-ms").unwrap(),
        CString::new(timeout_ms.to_string()).unwrap(),
        CString::new("--lock-fds").unwrap(),
        CString::new(fds).unwrap(),
    ];
    if let Some(path) = config_path {
        use std::os::unix::ffi::OsStrExt;
        if let Ok(path) = CString::new(path.as_os_str().as_bytes()) {
            args.push(CString::new("--config").unwrap());
            args.push(path);
        }
    }
    for path in preset_files {
        use std::os::unix::ffi::OsStrExt;
        if let Ok(path) = CString::new(path.as_os_str().as_bytes()) {
            args.push(CString::new("--preset-file").unwrap());
            args.push(path);
        }
    }
    let mut argv: Vec<*const libc::c_char> = args.iter().map(|arg| arg.as_ptr()).collect();
    argv.push(std::ptr::null());
    // Fallback if /proc is unavailable; prepared in the parent.
    let fallback = std::env::current_exe().ok().and_then(|path| {
        use std::os::unix::ffi::OsStrExt;
        CString::new(path.as_os_str().as_bytes()).ok()
    });

    let pid = unsafe { libc::fork() };
    if pid != 0 {
        // Parent (or fork failed): the refresh, if any, is detached;
        // never wait for it. A zombie lives only until we exit.
        return;
    }
    // Child: async-signal-safe calls only, then exec.
    unsafe {
        libc::setsid();
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
        if null >= 0 {
            libc::dup2(null, 0);
            libc::dup2(null, 1);
            libc::dup2(null, 2);
            if null > 2 {
                libc::close(null);
            }
        }
        libc::execve(
            c"/proc/self/exe".as_ptr(),
            argv.as_ptr(),
            environ as *const *const libc::c_char,
        );
        if let Some(path) = &fallback {
            libc::execve(
                path.as_ptr(),
                argv.as_ptr(),
                environ as *const *const libc::c_char,
            );
        }
        libc::_exit(127);
    }
}

/// Entry point of the detached refresh process. Always exits 0 and
/// prints nothing (stdio is /dev/null anyway); failures are recorded
/// as `#neg` markers so the foreground does not retry for a minute.
pub fn run(args: &[String]) -> i32 {
    let mut modules: Vec<String> = Vec::new();
    let mut deadline_ms: u64 = 1500;
    let mut config_path: Option<String> = None;
    let mut preset_files: Vec<PathBuf> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--modules" => {
                if let Some(list) = args.get(i + 1) {
                    modules = list
                        .split(',')
                        .filter(|id| matches!(*id, "publicip" | "weather"))
                        .map(str::to_string)
                        .collect();
                    i += 1;
                }
            }
            "--deadline-ms" => {
                if let Some(value) = args.get(i + 1) {
                    deadline_ms = value.parse().unwrap_or(1500).clamp(10, 10_000);
                    i += 1;
                }
            }
            "--config" => {
                config_path = args.get(i + 1).cloned();
                i += 1;
            }
            "--preset-file" => {
                if let Some(path) = args.get(i + 1) {
                    preset_files.push(PathBuf::from(path));
                    i += 1;
                }
            }
            // --lock-fds values are inherited fds; holding them open
            // until exit is the whole point, nothing to parse.
            "--lock-fds" => i += 1,
            _ => {}
        }
        i += 1;
    }
    if modules.is_empty() {
        return 0;
    }
    let Ok((mut cfg, cfg_path)) = Config::load(config_path.as_deref().map(Path::new)) else {
        return 0;
    };
    // Replay the foreground's preset overlays in application order.
    // A preset file that vanished or broke since spawn means the
    // effective settings are no longer known: bail out rather than
    // cache weather fetched for the wrong location/format/unit.
    for path in &preset_files {
        let Ok(content) = std::fs::read_to_string(path) else {
            return 0;
        };
        let preset_cfg = Config::parse_named(&content, path);
        if !preset_cfg.diagnostics.is_empty() {
            return 0;
        }
        cfg.overlay_preset(preset_cfg);
    }
    if !cfg.cache {
        return 0; // config changed since spawn; do not write cache
    }
    // Same file list (and order) the foreground fingerprinted:
    // main config first, then the preset files applied on top.
    let config_files: Vec<&Path> = cfg_path
        .iter()
        .map(PathBuf::as_path)
        .chain(preset_files.iter().map(PathBuf::as_path))
        .collect();
    let mut cache = if preset_files.is_empty() {
        CacheManager::new_for_modules(true, cfg_path.as_deref(), Some(&modules))
    } else {
        CacheManager::new_for_modules_with_files(true, &config_files, Some(&modules))
    };
    // Someone may have refreshed while we exec'd; only collect what
    // is still stale or missing. The `#neg` marker is not rechecked:
    // when spawned after a cold foreground failure, we are the retry
    // the marker was written for.
    let wanted: Vec<String> = modules
        .iter()
        .enumerate()
        .filter(|(slot, id)| {
            cache
                .get_value_any_age_at(Some(*slot), id)
                .is_none_or(|(_, age)| age > 3600)
        })
        .map(|(_, id)| id.clone())
        .collect();
    if wanted.is_empty() {
        return 0;
    }

    let start_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let deadline = Instant::now() + Duration::from_millis(deadline_ms);
    // Both modules in parallel under one shared deadline: total
    // refresh time is ~deadline, not 2x.
    let mut handles = Vec::new();
    for id in &wanted {
        let id = id.clone();
        let (weather_ip, weather_host) = (cfg.weather_ip.clone(), cfg.weather_host.clone());
        let (weather_location, weather_format, weather_imperial) = (
            cfg.weather_location.clone(),
            cfg.weather_format.clone(),
            cfg.weather_imperial,
        );
        let (primary, fallback) = (cfg.publicip_host.clone(), cfg.publicip_fallback.clone());
        let fail_id = id.clone();
        let handle = std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || {
                let result = match id.as_str() {
                    "publicip" => publicip::collect_with_deadline(&primary, &fallback, deadline),
                    _ => weather::collect_with_deadline(
                        &weather_ip,
                        &weather_host,
                        &weather_location,
                        &weather_format,
                        weather_imperial,
                        deadline,
                    ),
                };
                (id, result)
            });
        match handle {
            Ok(handle) => handles.push(handle),
            Err(_) => cache.set_negative(negative_marker(&fail_id)),
        }
    }
    for handle in handles {
        if let Ok((id, result)) = handle.join() {
            match result {
                Some((value, vars)) => {
                    cache.set_at(&id, value, vars, start_ts);
                    cache.clear_negative(negative_marker(&id));
                }
                // Keep any stale positive value; only the marker
                // moves, so the foreground keeps showing stale and
                // does not retry for a minute.
                None => cache.set_negative(negative_marker(&id)),
            }
        }
    }
    cache.save_retry();
    0
}
