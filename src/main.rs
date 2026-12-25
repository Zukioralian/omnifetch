mod allocator;
mod cache;
mod completion;
mod config;
mod export;
mod modules;
mod presets;
mod privacy;
mod refresh;
mod template;
mod tui;
mod ui;
mod utils;

#[global_allocator]
static GLOBAL_ALLOC: allocator::BumpAllocator = allocator::BumpAllocator::new();

use cache::CacheManager;
use config::Config;
use modules::{ALL_MODULES, CollectContext, ModuleInfo, ModuleOutput, find_module};
use presets::PRESETS;
use template::TemplateEngine;
use ui::renderer::Renderer;
use ui::themes::THEMES;

use std::collections::HashMap;
use std::env;
use std::path::PathBuf;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

type Collected = Option<(String, HashMap<String, String>)>;

/// Cached data is either the full record or just the display value when no
/// `[format]` template needs the raw variables.
enum Fetched {
    Full(String, HashMap<String, String>),
    Value(String),
}

enum Prefetched {
    Cached(Fetched),
    Running(JoinHandle<(Collected, Duration)>),
    /// Network module resolved by the stale-while-revalidate plan
    /// without collecting (fresh negative marker, or gated): the
    /// inline path must not fall through to a foreground collect.
    Skipped,
}

impl Prefetched {
    fn spawn(timing: bool, collect: impl FnOnce() -> Collected + Send + 'static) -> Option<Self> {
        thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || {
                let started = timing.then(Instant::now);
                let result = collect();
                (result, started.map_or(Duration::ZERO, |t| t.elapsed()))
            })
            .ok()
            .map(Self::Running)
    }
}

/// Prefetch candidates in spawn-priority order: local collectors by
/// expected duration (packages scans package databases, top scans
/// /proc, lm scans hwmon), then the network pair. `powerprofile` is
/// deliberately absent: it is a single sysfs file read, cheaper inline
/// than a thread spawn; its cache TTL still applies on the inline path.
const PREFETCH_IDS: [&str; 5] = ["packages", "top", "lm", "publicip", "weather"];

struct Prefetch {
    pending: [Option<Prefetched>; PREFETCH_IDS.len()],
    /// Worker budget left for an inline `top` scan after charging the
    /// local prefetch threads actually spawned.
    inline_top_workers: usize,
    /// Network modules to refresh in a detached process after the
    /// collection (stale values were shown, or a cold foreground
    /// attempt failed). Bits from `refresh::module_bit`.
    refresh_mask: u8,
    /// Per-prefetch-slot failure handling for network workers: on a
    /// cold foreground failure, write this `#neg` marker and add
    /// this bit to the refresh mask.
    net_on_failure: [Option<(&'static str, u8)>; PREFETCH_IDS.len()],
    /// `--show-errors` reason for a `Skipped` network slot (gated or
    /// fresh negative marker); `None` unless errors are shown.
    skip_reason: [Option<&'static str>; PREFETCH_IDS.len()],
}

/// How the cache is configured for this run. `--no-cache` and
/// `cache = false` must be distinguishable: only the explicit flag
/// earns the long network deadline.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CacheMode {
    Enabled,
    NoCacheFlag,
    DisabledByConfig,
}

/// Stale-while-revalidate plan for one network module. The network
/// never blocks a normal run: a cached value of any age is shown
/// immediately and refreshed in the background; only a cold module
/// (no value at all) waits, and only for the short foreground
/// budget; the long budget is reserved for explicit
/// `--network --no-cache` and for the background refresh itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NetworkPlan {
    /// `[values]` override supplies the value.
    Override,
    /// Cached value within its TTL: show, do nothing.
    Fresh,
    /// Show the stale value, refresh in the background.
    StaleRefresh,
    /// Show the stale value; a recent attempt/failure marker
    /// suppresses another background refresh for now.
    StaleNoRefresh,
    /// No value: collect in the foreground with the short budget.
    /// On failure, record the negative marker and refresh in the
    /// background when `refresh_on_failure` (cache enabled).
    ColdForeground { refresh_on_failure: bool },
    /// No value and a fresh negative marker: skip silently.
    SkipNegative,
    /// Explicit `--network --no-cache`: collect with the long
    /// budget, no cache reads or writes, no background.
    LongForeground,
    /// No `--network` and no fresh cached value: do not collect,
    /// do not show stale, generate no traffic.
    Gated,
}

struct NetworkPlanInput {
    network_enabled: bool,
    cache_mode: CacheMode,
    has_override: bool,
    /// Age of the positive record, if any.
    positive_age: Option<u64>,
    /// Age of the `#neg` failure marker, if any.
    negative_age: Option<u64>,
    /// Age of the `#try` attempt marker, if any.
    attempt_age: Option<u64>,
}

/// Positive TTL for network modules, matching `cache_ttl`.
const NETWORK_TTL_SECS: u64 = 3600;
/// A failed refresh suppresses retries for this long.
const NETWORK_NEGATIVE_SECS: u64 = 60;
/// A spawned refresh suppresses duplicate spawns for this long
/// (the flock is the hard guard; this covers a killed refresh).
const NETWORK_ATTEMPT_SECS: u64 = 30;

fn plan_network(input: NetworkPlanInput) -> NetworkPlan {
    if input.has_override {
        return NetworkPlan::Override;
    }
    if !input.network_enabled {
        // Fresh cache is shown even without --network, as before;
        // stale is not, and no traffic is generated either way.
        return match input.positive_age {
            Some(age) if age <= NETWORK_TTL_SECS => NetworkPlan::Fresh,
            _ => NetworkPlan::Gated,
        };
    }
    match input.cache_mode {
        // Explicit --network --no-cache: the user asked to wait.
        CacheMode::NoCacheFlag => NetworkPlan::LongForeground,
        // cache = false: collect with the short budget, but never
        // write cache records or spawn a background refresh.
        CacheMode::DisabledByConfig => NetworkPlan::ColdForeground {
            refresh_on_failure: false,
        },
        CacheMode::Enabled => match input.positive_age {
            Some(age) if age <= NETWORK_TTL_SECS => NetworkPlan::Fresh,
            Some(_) => {
                let suppressed = input
                    .negative_age
                    .is_some_and(|age| age <= NETWORK_NEGATIVE_SECS)
                    || input
                        .attempt_age
                        .is_some_and(|age| age <= NETWORK_ATTEMPT_SECS);
                if suppressed {
                    NetworkPlan::StaleNoRefresh
                } else {
                    NetworkPlan::StaleRefresh
                }
            }
            None => {
                if input
                    .negative_age
                    .is_some_and(|age| age <= NETWORK_NEGATIVE_SECS)
                {
                    NetworkPlan::SkipNegative
                } else {
                    NetworkPlan::ColdForeground {
                        refresh_on_failure: true,
                    }
                }
            }
        },
    }
}

const NETWORK_GATED_REASON: &str =
    "network module skipped: --network is not set and no fresh cached value exists";
const NETWORK_NEGATIVE_REASON: &str =
    "skipped: a recent network fetch failed (negative cache, 60s); a background refresh will retry";

/// Why a module produced no value, for `--show-errors`. Only built
/// when errors are shown; the default run collects no reasons.
fn empty_module_reason(
    mod_id: &str,
    mod_info: Option<&ModuleInfo>,
    network_enabled: bool,
) -> std::borrow::Cow<'static, str> {
    use std::borrow::Cow;
    if mod_info.is_none_or(|module| module.id != mod_id) {
        return Cow::Borrowed("unknown module ID (see --list-modules)");
    }
    if matches!(mod_id, "publicip" | "weather") {
        return Cow::Borrowed(if network_enabled {
            "no value: the fetch failed or timed out within the network deadline"
        } else {
            NETWORK_GATED_REASON
        });
    }
    // Hints for the common environment-shaped absences; everything
    // else is a device/source the collector could not find or read.
    Cow::Borrowed(match mod_id {
        "editor" => "no value: neither $VISUAL nor $EDITOR is set",
        "locale" => "no value: no locale in $LC_ALL/$LC_MESSAGES/$LANG",
        "git" => "no value: not inside a git repository (or git is unavailable)",
        "command" | "custom" => "no value: nothing configured under [format] for this module",
        "quote" => "no value: no quotes source available",
        "disk" => {
            "no value: no mount passed the disk filters (see disk_folders / disk_show_removable)"
        }
        "gpu" => {
            "no value: no GPU found, or every GPU was hidden by gpu_hide_integrated/gpu_hide_discrete"
        }
        _ => "no value: device or data source not present or not readable",
    })
}

/// Short host name: the part before the first dot.
fn short_host(host: &str) -> &str {
    host.split('.').next().unwrap_or(host)
}

/// Fully qualified name for `short` from `/etc/hosts` content: the
/// first dotted alias on a line that also names the short host.
/// Pure, so the lookup is testable without touching the real file.
fn fqdn_from_hosts(short: &str, hosts: &str) -> Option<String> {
    for line in hosts.lines() {
        let line = line.split('#').next().unwrap_or("");
        let mut names = line.split_whitespace();
        let _address = names.next()?;
        let names: Vec<&str> = names.collect();
        if names.contains(&short)
            && let Some(fqdn) = names
                .iter()
                .find(|name| name.contains('.') && short_host(name) == short)
        {
            return Some((*fqdn).to_string());
        }
    }
    None
}

/// FQDN for the title: the configured host name as-is when it is
/// already dotted, else an `/etc/hosts` lookup. No DNS/NSS traffic:
/// a fetch tool must not block on name resolution. Falls back to
/// the host name itself when no qualified name is known.
fn resolve_fqdn(host: &str) -> String {
    if host.contains('.') {
        return host.to_string();
    }
    std::fs::read_to_string("/etc/hosts")
        .ok()
        .and_then(|hosts| fqdn_from_hosts(host, &hosts))
        .unwrap_or_else(|| host.to_string())
}

/// Full user name from a GECOS field: the part before the first
/// comma, falling back to the login name when empty.
fn gecos_full_name(gecos: Option<&str>, fallback: &str) -> String {
    gecos
        .map(|gecos| gecos.split(',').next().unwrap_or("").trim())
        .filter(|name| !name.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

fn prefetch(
    ids: &[String],
    cfg: &Config,
    cache: &CacheManager,
    network_enabled: bool,
    cache_mode: CacheMode,
    timing: bool,
) -> Prefetch {
    // Extra threads beyond main that the affinity mask affords. Local
    // prefetch threads and top's internal workers share this budget;
    // network threads block on I/O and are not charged against it.
    // 1 core: budget 0, everything inline and top sequential.
    // 2 cores: budget 1, a single local worker by the priority above
    // (packages > top > lm) and top gets no internal workers.
    // >= 3 cores: prefetch threads spawn in priority order and top's
    // internal workers take whatever budget remains.
    let budget = utils::local_worker_budget();
    let mut result = Prefetch {
        pending: [const { None }; PREFETCH_IDS.len()],
        inline_top_workers: budget,
        refresh_mask: 0,
        net_on_failure: [None; PREFETCH_IDS.len()],
        skip_reason: [None; PREFETCH_IDS.len()],
    };
    // A configured command can change what subsequent collectors observe.
    if ids.len() < 2
        || (cfg
            .format
            .get("command")
            .is_some_and(|cmd| !cmd.trim().is_empty())
            && ids.iter().any(|id| id == "command"))
    {
        return result;
    }
    // Only overlap modules that are heavy enough to pay for a thread.
    let heavy_selected = ids
        .iter()
        .filter(|id| matches!(id.as_str(), "top" | "lm" | "packages"))
        .count();
    let local_work = ids.len() >= 3 || heavy_selected >= 2;

    // First pass: cache hits resolve without a thread or budget;
    // misses record whether they want a spawn.
    let mut want_spawn = [false; PREFETCH_IDS.len()];
    for (i, &id) in PREFETCH_IDS.iter().enumerate() {
        if cfg.values.contains_key(id) {
            continue;
        }
        // The slot is the module's index in `ids`, matching the order
        // the cache resolved its records in.
        let Some(slot) = ids.iter().position(|selected| selected == id) else {
            continue;
        };
        if i >= 3 {
            // Network pair: stale-while-revalidate plan instead of a
            // plain TTL hit/miss. A stale value resolves as Cached
            // (shown immediately) and schedules a background refresh;
            // only a cold module spawns a foreground worker, with the
            // short budget (long only for --network --no-cache).
            let fetched_age = if cfg.format.contains_key(id) {
                cache
                    .get_full_any_age_at(Some(slot), id)
                    .map(|(val, raw, age)| (Fetched::Full(val, raw), age))
            } else {
                cache
                    .get_value_any_age_at(Some(slot), id)
                    .map(|(val, age)| (Fetched::Value(val.to_string()), age))
            };
            let plan = plan_network(NetworkPlanInput {
                network_enabled,
                cache_mode,
                has_override: false,
                positive_age: fetched_age.as_ref().map(|(_, age)| *age),
                negative_age: cache.entry_age_at(None, refresh::negative_marker(id)),
                attempt_age: cache.entry_age_at(None, refresh::attempt_marker(id)),
            });
            match plan {
                NetworkPlan::Fresh | NetworkPlan::StaleNoRefresh => {
                    if let Some((fetched, _)) = fetched_age {
                        result.pending[i] = Some(Prefetched::Cached(fetched));
                    }
                }
                NetworkPlan::StaleRefresh => {
                    if let Some((fetched, _)) = fetched_age {
                        result.pending[i] = Some(Prefetched::Cached(fetched));
                        result.refresh_mask |= refresh::module_bit(id);
                    }
                }
                NetworkPlan::SkipNegative | NetworkPlan::Gated => {
                    result.pending[i] = Some(Prefetched::Skipped);
                    if cfg.show_errors {
                        result.skip_reason[i] = Some(match plan {
                            NetworkPlan::Gated => NETWORK_GATED_REASON,
                            _ => NETWORK_NEGATIVE_REASON,
                        });
                    }
                }
                NetworkPlan::ColdForeground { refresh_on_failure } => {
                    want_spawn[i] = true;
                    if refresh_on_failure {
                        result.net_on_failure[i] =
                            Some((refresh::negative_marker(id), refresh::module_bit(id)));
                    }
                }
                NetworkPlan::LongForeground => want_spawn[i] = true,
                NetworkPlan::Override => {}
            }
            continue;
        }
        let ttl = cache_ttl(id);
        if id == "lm" || ttl.is_some() {
            // Decode metadata only when a `[format]` template needs
            // the raw variables; otherwise borrow the value.
            let cached = if cfg.format.contains_key(id) {
                cache
                    .get_at(Some(slot), id, ttl)
                    .map(|(val, raw)| Fetched::Full(val, raw))
            } else {
                cache
                    .get_value_at(Some(slot), id, ttl)
                    .map(|val| Fetched::Value(val.to_string()))
            };
            if let Some(entry) = cached {
                result.pending[i] = Some(Prefetched::Cached(entry));
                continue;
            }
        }
        // A fresh negative entry means the collector recently proved
        // the module unavailable; do not spawn a thread to re-prove it.
        if negative_cache_ttl(id).is_some_and(|ttl| cache.negative_fresh_at(Some(slot), id, ttl)) {
            continue;
        }
        want_spawn[i] = local_work;
    }

    // Top's internal workers are decided before spawning it: planned
    // local spawns (priority order, capped by budget) are charged
    // first, the remainder is top's. If a spawn then fails, a later
    // candidate takes its budget slot, keeping the total charge.
    // One shared deadline per budget class, so publicip and weather
    // together wait at most the budget, not twice it.
    let fg_deadline = Instant::now()
        + Duration::from_millis(
            cfg.network_foreground_timeout_ms
                .min(cfg.network_timeout_ms),
        );
    let long_deadline = Instant::now() + Duration::from_millis(cfg.network_timeout_ms);
    let net_deadline = if cache_mode == CacheMode::NoCacheFlag {
        long_deadline
    } else {
        fg_deadline
    };
    let planned_local = want_spawn[..3]
        .iter()
        .filter(|&&want| want)
        .count()
        .min(budget);
    let top_internal_workers = budget - planned_local;
    let mut spawned_local = 0usize;
    for (i, &id) in PREFETCH_IDS.iter().enumerate() {
        if !want_spawn[i] || (i < 3 && spawned_local >= budget) {
            continue;
        }
        let spawned = match id {
            "packages" => Prefetched::spawn(timing, modules::system::packages::collect),
            "top" => Prefetched::spawn(timing, move || {
                modules::detail::top::collect_with_budget(top_internal_workers)
            }),
            "lm" => Prefetched::spawn(timing, modules::detail::lm::collect),
            "publicip" => {
                let primary = cfg.publicip_host.clone();
                let fallback = cfg.publicip_fallback.clone();
                Prefetched::spawn(timing, move || {
                    modules::network::publicip::collect_with_deadline(
                        &primary,
                        &fallback,
                        net_deadline,
                    )
                })
            }
            "weather" => {
                let ip = cfg.weather_ip.clone();
                let host = cfg.weather_host.clone();
                let location = cfg.weather_location.clone();
                let format = cfg.weather_format.clone();
                let imperial = cfg.weather_imperial;
                Prefetched::spawn(timing, move || {
                    modules::network::weather::collect_with_deadline(
                        &ip,
                        &host,
                        &location,
                        &format,
                        imperial,
                        net_deadline,
                    )
                })
            }
            _ => None,
        };
        if spawned.is_some() {
            if i < 3 {
                spawned_local += 1;
            }
            result.pending[i] = spawned;
        }
    }
    result.inline_top_workers = budget.saturating_sub(spawned_local);
    result
}

fn is_volatile(id: &str) -> bool {
    matches!(
        id,
        "memory" | "swap" | "disk" | "diskio" | "cpuusage" | "loadavg" | "uptime"
            | "processes" | "top" | "netio" | "battery" | "cputemp" | "brightness"
            | "poweradapter" | "datetime" | "wifi"
            | "terminal" | "shell" | "terminalsize" | "terminalfont" | "terminaltheme" | "editor"
            // Purely env-derived: a cached value from a run under a
            // different LANG/LC_* must never be served (cache_ttl None
            // means no expiry, so volatile is the only safe class).
            | "locale"
    )
}

/// Modules whose *absence* is expensive to re-prove (PCI / ICD directory
/// scans) and changes rarely. Their negative result is cached for this
/// many seconds; a package install invalidates it sooner via the cache's
/// package-db mtime check, and `--no-cache` bypasses it entirely.
fn negative_cache_ttl(id: &str) -> Option<u64> {
    match id {
        // PCI / ICD enumeration for hardware that is not there, and
        // hotpluggable peripherals/display: a device plugged in (or a
        // display session started) appears within a minute. These
        // match the positive TTLs in `cache_ttl` where one exists.
        "gpu" | "gpudriver" | "vulkan" | "opengl" | "opencl" | "display" | "resolution"
        | "bluetooth" | "bluetoothradio" | "camera" | "gamepad" | "mouse" | "keyboard"
        // Absence re-proved every run before: DMI board string, a
        // touchpad that is not there, hwmon sensors, container
        // runtimes, GTK font/wallpaper and the audio server. All can
        // appear (hotplug, session start, daemon start), so the same
        // one-minute bound as the peripherals above.
        | "board" | "touchpad" | "lm" | "font" | "wallpaper" | "audioserver"
        // Session/visual absence: proving there is no WM costs a
        // /proc scan, theme/icons/cursor/de re-open their candidate
        // files. A graphical session started meanwhile shows up
        // within a minute, like display/resolution above.
        | "wm" | "de" | "theme" | "icons" | "cursor" => {
            Some(60)
        }
        // Matches the positive TTL, like powerprofile below.
        "containers" => Some(30),
        // Matches the positive TTL; a power-profiles daemon started
        // meanwhile shows up within 30 seconds.
        "powerprofile" => Some(30),
        // No packages found. Deliberately much shorter than the
        // positive 900 s TTL: `collect` also returns None for
        // unreadable databases, a different HOME (user flatpak), a
        // custom pacman DBPath, or managers the cache does not track
        // (flatpak/snap/apk/emerge/eopkg installs change no tracked
        // database), so a long negative entry could hide a working
        // setup for 15 minutes. One minute still avoids re-proving
        // absence on every run.
        "packages" => Some(60),
        // TPM presence changes with firmware settings, i.e. across a
        // reboot, which invalidates the cache anyway; the TTL only
        // bounds staleness if a TPM appears some other way.
        "tpm" => Some(300),
        _ => None,
    }
}

fn cache_ttl(id: &str) -> Option<u64> {
    match id {
        "publicip" | "weather" => Some(3600),
        "packages" | "devenv" => Some(900),
        "theme" | "icons" | "cursor" | "wallpaper" | "wm" | "de" => Some(300),
        "display" | "resolution" | "displayserver" | "bluetooth" | "bluetoothradio" | "gamepad"
        | "mouse" | "keyboard" | "camera" | "dns" => Some(60),
        "powerprofile" | "localip" | "netadapter" | "containers" | "users" => Some(30),
        _ => None,
    }
}

/// Split a module list on commas/ASCII whitespace, from raw bytes so
/// non-UTF-8 CLI values cannot panic the way `env::args()` did.
fn module_ids(list: &[u8]) -> impl Iterator<Item = &[u8]> {
    list.split(|b| *b == b',' || b.is_ascii_whitespace())
        .filter(|id| !id.is_empty())
}

/// Timing lines are buffered and written once: `eprintln!` per line
/// cost ~17 write syscalls per module on the unbuffered stderr,
/// which inflated `--all --timing` by over a millisecond and made
/// the stage totals lie. The buffer lives in a thread-local because
/// flush order is module order on the main thread only.
fn print_time(label: &str, elapsed: Duration) {
    use std::fmt::Write as _;
    TIMING_LINES.with(|lines| {
        let _ = writeln!(
            lines.borrow_mut(),
            "{label:<16} {:>8.3} ms",
            elapsed.as_secs_f64() * 1000.0
        );
    });
}

thread_local! {
    static TIMING_LINES: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

fn flush_timing() {
    TIMING_LINES.with(|lines| {
        let text = std::mem::take(&mut *lines.borrow_mut());
        if !text.is_empty() {
            eprint!("{text}");
        }
    });
}

fn print_help() {
    // One write instead of a locked, line-buffered println! per line.
    print!(
        r#"omnifetch - Fast system information fetcher

USAGE:
    omnifetch [OPTIONS]

OPTIONS:
    -h, --help               Print this help
    -V, --version            Print version
    -l, --logo <NAME>        Logo: auto, none, mini, or distro ID
        --logo-mini          Use the mini ASCII logo
        --logo-top           Render logo above table
    -i, --image <PATH>       Image logo (kitty/Ghostty/WezTerm/iTerm2 terminals;
                             PNG for kitty, PNG/JPEG/GIF for iTerm2; falls back
                             to the ASCII logo elsewhere, in pipes and with
                             --no-color/NO_COLOR)
        --image-cols <N>     Image width in terminal cells (1..=200)
        --image-rows <N>     Image height in terminal cells (1..=100)
        --image-protocol <P> Image protocol: auto, kitty, iterm2, none
        --border             Wrap output in unicode border
        --border-title <AL>  Border title alignment: left, center, right
        --nerd               Prefix module keys with Nerd Font icons
        --nerd-only          Show only icons, hide text keys
        --key-language <L>   Module key label language: en (default), ru,
                             or auto (Russian on a ru locale); overrides
                             [style] key_language. JSON is not translated
    -j, --json               Print raw JSON instead of table
        --no-color           Disable colors
        --privacy            Mask user/host, IPs, serials and home paths
                             (for screenshots; also `privacy = true` in config)
        --no-privacy         Override `privacy = true` from the config
    -T, --timing             Print module and stage timings to stderr
        --no-cache           Disable module data caching
        --show-errors        Explain on stderr why requested modules are
                             empty or skipped (config: show_errors = true)
    -t, --theme <NAME>       Apply theme: catppuccin, tokyo-night, nord, etc.
        --list-themes        List built-in themes and exit
        --gradient <NAME>    Apply gradient to logo
    -f, --fast               Minimal module set, maximum speed
    -a, --all                Every available module
    -p, --preset <NAME>      Layout preset: built-in, or a user preset file
                             ~/.config/omnifetch/presets/<NAME>.toml (user
                             files shadow built-ins of the same name)
        --list-presets       List presets with descriptions and sources
    -m, --modules <LIST>     Comma- or space-separated module IDs
        --exclude <LIST>     Skip module IDs after selection (repeatable)
        --list-modules       Print every module ID and exit
        --network            Enable network modules: publicip, weather (cached values
                             print instantly and refresh in the background; only
                             --network --no-cache waits for the network)
        --quotes-file <PATH> Use a custom quotes file (text|author per line)
        --git                Git statistics for current repository
    -c, --config <PATH>      Load config file (TOML subset, see CONFIG.md)
        --check-config       Validate configuration without collecting data
        --gen-config [PATH]  Interactive config wizard on a terminal
                             (example template when piped, with `-`, or
                             with --gen-config-force)
        --gen-config-force   Write the example template without asking
"#
    );
}

/// One module's resolved outcome, held until every earlier slot has
/// resolved so output, cache writes, unavailable warnings and timing
/// lines are all emitted in the original module order even when a
/// prefetched module finishes after later inline modules.
struct Slot<'a> {
    output: Option<ModuleOutput>,
    cache_set: Option<(&'a str, String, HashMap<String, String>)>,
    cache_negative: Option<&'a str>,
    timing: Option<(&'a str, Duration)>,
    unavailable: Option<&'static str>,
    /// `--show-errors` explanation for an empty module, in module
    /// order like everything else a slot carries.
    error: Option<(&'a str, std::borrow::Cow<'static, str>)>,
}

impl Slot<'_> {
    fn empty() -> Self {
        Self {
            output: None,
            cache_set: None,
            cache_negative: None,
            timing: None,
            unavailable: None,
            error: None,
        }
    }

    fn output(output: ModuleOutput) -> Self {
        Self {
            output: Some(output),
            cache_set: None,
            cache_negative: None,
            timing: None,
            unavailable: None,
            error: None,
        }
    }
}

/// A prefetched module still running while inline modules proceed.
/// Joined when inline work runs out — or earlier if a duplicate of the
/// same ID appears, so the duplicate observes exactly the cache state
/// the old join-in-place loop would have left for it.
struct Deferred<'a> {
    index: usize,
    mod_id: &'a str,
    key_label: String,
    mod_info: Option<&'static ModuleInfo>,
    job: JoinHandle<(Collected, Duration)>,
    volatile: bool,
    timing: bool,
    /// Cold network failure handling: `#neg` marker + refresh bit.
    net_on_failure: Option<(&'static str, u8)>,
}

struct Collection<'a> {
    slots: Vec<Option<Slot<'a>>>,
    next_flush: usize,
    output_items: Vec<ModuleOutput>,
    unavailable: Vec<&'static str>,
    errors: Vec<(&'a str, std::borrow::Cow<'static, str>)>,
    distro_id: String,
}

impl<'a> Collection<'a> {
    fn new(module_count: usize) -> Self {
        Self {
            slots: (0..module_count).map(|_| None).collect(),
            next_flush: 0,
            output_items: Vec::with_capacity(module_count),
            unavailable: Vec::new(),
            errors: Vec::new(),
            distro_id: "linux".to_string(),
        }
    }

    /// Emit the longest resolved prefix of slots, in module order.
    fn flush(&mut self, cache: &mut CacheManager, cache_enabled: bool) {
        while self.next_flush < self.slots.len() {
            let Some(slot) = self.slots[self.next_flush].take() else {
                break;
            };
            self.next_flush += 1;
            if cache_enabled {
                if let Some((id, value, raw)) = slot.cache_set {
                    cache.set(id, value, raw);
                }
                if let Some(id) = slot.cache_negative {
                    cache.set_negative(id);
                }
            }
            if let Some((id, elapsed)) = slot.timing {
                print_time(id, elapsed);
            }
            if let Some(output) = slot.output {
                if output.id == "os"
                    && let Some(id) = output.raw_data.get("id")
                {
                    self.distro_id = id.clone();
                }
                self.output_items.push(output);
            }
            if let Some(id) = slot.unavailable
                && !self.unavailable.contains(&id)
            {
                self.unavailable.push(id);
            }
            if let Some((id, reason)) = slot.error
                && !self.errors.iter().any(|(seen, _)| *seen == id)
            {
                self.errors.push((id, reason));
            }
        }
    }

    fn place(
        &mut self,
        index: usize,
        mut slot: Slot<'a>,
        cache: &mut CacheManager,
        cache_enabled: bool,
    ) {
        // Apply the cache write immediately, even if this slot sits
        // behind a deferred worker and cannot flush yet: a duplicate
        // of this module later in the list must hit the overlay (or
        // the negative entry) exactly as it did when collection was
        // strictly in-order, instead of re-collecting. Output,
        // timing and unavailable still flush in module order; cache
        // writes for one id cannot be reordered by this, because a
        // duplicate of a deferred id joins it before collecting.
        if cache_enabled {
            if let Some((id, value, raw)) = slot.cache_set.take() {
                cache.set(id, value, raw);
            }
            if let Some(id) = slot.cache_negative.take() {
                cache.set_negative(id);
            }
        }
        self.slots[index] = Some(slot);
        self.flush(cache, cache_enabled);
    }

    /// Join one deferred worker and flush whatever prefix that unblocks.
    /// A panicked worker resolves as unavailable instead of taking the
    /// process down (note: release builds use panic=abort, so there a
    /// worker panic still aborts; this covers unwind builds/tests).
    #[allow(clippy::too_many_arguments)]
    fn join_deferred(
        &mut self,
        deferred: &mut Vec<Deferred<'a>>,
        position: usize,
        cache: &mut CacheManager,
        cache_enabled: bool,
        explicit_selection: bool,
        git_enabled: bool,
        network_enabled: bool,
        cfg: &Config,
        template_engine: &TemplateEngine,
        refresh_mask: &mut u8,
    ) {
        let job = deferred.remove(position);
        let (result, elapsed) = job.job.join().unwrap_or((None, Duration::ZERO));
        let failed = result.is_none();
        let mut slot = resolve_slot(
            job.mod_id,
            job.mod_info,
            job.key_label,
            result.map(|(val, raw)| Fetched::Full(val, raw)),
            !job.volatile,
            job.timing.then_some(elapsed),
            explicit_selection,
            git_enabled,
            network_enabled,
            cfg,
            template_engine,
            None,
        );
        if failed && let Some((marker, bit)) = job.net_on_failure {
            slot.cache_negative = Some(marker);
            *refresh_mask |= bit;
        }
        self.place(job.index, slot, cache, cache_enabled);
    }
}

/// Turn a collected (or cache-fetched) result into a slot: formatted
/// output or unavailable marker, plus the cache write and timing line
/// to replay at flush time, in module order.
#[allow(clippy::too_many_arguments)]
fn resolve_slot<'a>(
    mod_id: &'a str,
    mod_info: Option<&'static ModuleInfo>,
    key_label: String,
    collected: Option<Fetched>,
    cache_miss: bool,
    timing: Option<Duration>,
    explicit_selection: bool,
    git_enabled: bool,
    network_enabled: bool,
    cfg: &Config,
    template_engine: &TemplateEngine,
    // `--show-errors` reason known at the skip site (negative
    // cache, network gating); `None` derives a generic one.
    reason: Option<std::borrow::Cow<'static, str>>,
) -> Slot<'a> {
    let mut slot = Slot {
        output: None,
        cache_set: None,
        cache_negative: None,
        timing: timing.map(|elapsed| (mod_id, elapsed)),
        unavailable: None,
        error: None,
    };
    if cache_miss {
        match collected.as_ref() {
            Some(Fetched::Full(val, raw)) if !val.is_empty() => {
                slot.cache_set = Some((mod_id, val.clone(), raw.clone()));
            }
            None if negative_cache_ttl(mod_id).is_some() => {
                slot.cache_negative = Some(mod_id);
            }
            _ => {}
        }
    }
    if let Some(fetched) = collected {
        let (mut raw_val, mut vars) = match fetched {
            Fetched::Full(val, vars) => (val, vars),
            Fetched::Value(val) => (val, HashMap::new()),
        };
        // Privacy masking happens here, after the cache write above
        // captured the real value: the cache always stores real
        // data (a privacy run cannot poison it with masks), and a
        // cached real value is masked on the way out, before any
        // [format] template, table, JSON or export sees it.
        // [values] overrides are user-authored text and are not
        // masked (documented in CONFIG.md).
        if cfg.privacy && !cfg.values.contains_key(mod_id) {
            privacy::mask_module(mod_id, &mut raw_val, &mut vars);
        }
        let formatted_val = if let Some(fmt) = cfg.format.get(mod_id) {
            template_engine.render(fmt, &vars)
        } else {
            raw_val
        };
        slot.output = Some(ModuleOutput {
            id: mod_info.map(|m| m.id).unwrap_or("custom"),
            key: key_label,
            value: formatted_val,
            raw_data: vars,
        });
    } else if let Some(module) = mod_info.filter(|module| module.id == mod_id) {
        let enabled = !module.is_network || network_enabled;
        let explicit = explicit_selection
            || (git_enabled && module.id == "git")
            || (network_enabled && module.is_network);
        if enabled && explicit {
            slot.unavailable = Some(module.id);
        }
    }
    if slot.output.is_none() && cfg.show_errors {
        // Every requested-but-empty module gets an explanation,
        // including unknown IDs the unavailable warning never
        // covered. Diagnostics go to stderr only; stdout (table,
        // JSON, export) is untouched.
        slot.error = Some((
            mod_id,
            reason.unwrap_or_else(|| empty_module_reason(mod_id, mod_info, network_enabled)),
        ));
    }
    slot
}

/// Module selection priority: `-m` > preset modules (CLI `-p`,
/// `--all`/`--fast`, or config `preset`/`fast`, already resolved by
/// the caller) > config `modules`. A settings-only user preset
/// resolves to no module list, so the config list stands. Returns
/// the module IDs and whether the selection was explicit (for
/// unavailable warnings).
fn select_modules(
    modules_arg: Option<Vec<String>>,
    preset_modules: Option<Vec<String>>,
    preset_explicit: bool,
    git_enabled: bool,
    cfg: &mut Config,
) -> (Vec<String>, bool) {
    if let Some(mods) = modules_arg {
        return (mods, true);
    }
    if let Some(mods) = preset_modules {
        return (mods, preset_explicit);
    }
    if git_enabled && !cfg.modules.iter().any(|id| id == "git") {
        cfg.modules.push("git".to_string());
    }
    let explicit = cfg.modules_explicit || preset_explicit;
    (std::mem::take(&mut cfg.modules), explicit)
}

/// Built-in preset module list by name (`all` / `minimal` for the
/// `--all` / `--fast` aliases, which always mean the built-ins even
/// when a user file shadows the name).
fn builtin_preset_modules(name: &str) -> Option<Vec<String>> {
    presets::find_preset(name)
        .map(|preset| preset.modules.iter().map(|&id| id.to_string()).collect())
}

fn main() {
    // args_os + byte comparison: `env::args()` panics on non-UTF-8
    // arguments. Flag names match on bytes; values convert lossily
    // where a String is required and stay OsString for paths.
    use std::os::unix::ffi::OsStrExt;
    let mut args = env::args_os();
    let _ = args.next(); // program name
    let first_arg = args.next();
    // Detached network refresh (spawned by a normal --network run):
    // handled before any other parsing, never renders, never spawns
    // another refresh.
    if first_arg
        .as_ref()
        .is_some_and(|arg| arg.as_bytes() == refresh::REFRESH_FLAG.as_bytes())
    {
        let rest: Vec<String> = args.map(|arg| arg.to_string_lossy().into_owned()).collect();
        std::process::exit(refresh::run(&rest));
    }
    let mut args = first_arg.into_iter().chain(args);

    let mut custom_config: Option<PathBuf> = None;
    let mut custom_logo: Option<String> = None;
    let mut logo_mini = false;
    let mut logo_top = false;
    let mut border = false;
    let mut border_title_align: Option<String> = None;
    let mut nerd = false;
    let mut nerd_only = false;
    let mut key_language_arg: Option<config::KeyLanguage> = None;
    let mut json_mode = false;
    let mut no_color = false;
    let mut timing = false;
    let mut no_cache = false;
    let mut show_errors = false;
    let mut theme_arg: Option<String> = None;
    let mut gradient_arg: Option<String> = None;
    let mut fast_mode = false;
    let mut all_mode = false;
    let mut preset_arg: Option<String> = None;
    let mut modules_arg: Option<Vec<String>> = None;
    let mut excluded = Vec::new();
    let mut check_config = false;
    let mut network_enabled = false;
    let mut git_enabled = false;
    let mut quotes_file: Option<PathBuf> = None;
    let mut image_arg: Option<PathBuf> = None;
    let mut image_cols_arg: Option<usize> = None;
    let mut image_rows_arg: Option<usize> = None;
    let mut image_protocol_arg: Option<crate::ui::image::ProtocolChoice> = None;
    let mut export_target: Option<PathBuf> = None;
    let mut gen_config_force = false;
    let mut privacy_arg: Option<bool> = None;

    while let Some(arg) = args.next() {
        match arg.as_bytes() {
            b"-h" | b"--help" => {
                print_help();
                return;
            }
            b"-V" | b"--version" => {
                println!("omnifetch {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            b"--list-modules" => {
                use std::fmt::Write as _;
                let mut out = String::with_capacity(ALL_MODULES.len() * 64);
                for m in ALL_MODULES {
                    let _ = writeln!(
                        out,
                        "{:<16} [{}] - {}",
                        m.id,
                        m.category.name(),
                        m.description
                    );
                }
                print!("{out}");
                return;
            }
            b"--list-presets" => {
                use std::fmt::Write as _;
                // The one place besides an explicit `-p` that looks
                // at the user presets directory.
                let user = presets::list_user_presets(&presets::user_preset_dirs());
                let width = PRESETS
                    .iter()
                    .map(|p| p.name.len())
                    .chain(user.iter().map(|p| p.name.len()))
                    .max()
                    .unwrap_or(14)
                    .max(14);
                let mut out = String::with_capacity(1024);
                let _ = writeln!(
                    out,
                    "{:<width$} {:<8} {:<18} Description",
                    "Preset", "Modules", "Source"
                );
                let _ = writeln!(out, "{:-<width$} {:-<8} {:-<18} {:-<30}", "", "", "", "");
                for p in PRESETS {
                    let shadowed = user.iter().any(|u| u.name.eq_ignore_ascii_case(p.name));
                    let source = if shadowed {
                        "built-in (shadowed)"
                    } else {
                        "built-in"
                    };
                    let _ = writeln!(
                        out,
                        "{:<width$} {:<8} {:<18} {}",
                        p.name,
                        p.module_count(),
                        source,
                        p.description
                    );
                }
                for p in &user {
                    let count = p
                        .module_count
                        .map(|count| count.to_string())
                        .unwrap_or_else(|| "-".to_string());
                    let description = match (&p.error, &p.description) {
                        (Some(error), _) => format!("invalid: {error}"),
                        (None, Some(description)) => description.clone(),
                        (None, None) => p.path.display().to_string(),
                    };
                    let _ = writeln!(
                        out,
                        "{:<width$} {:<8} {:<18} {}",
                        p.name, count, "user", description
                    );
                }
                print!("{out}");
                return;
            }
            b"--list-themes" => {
                let mut out = String::with_capacity(THEMES.len() * 16);
                for t in THEMES {
                    out.push_str(t.name);
                    out.push('\n');
                }
                print!("{out}");
                return;
            }
            b"--completion" => {
                let sh = args.next().map(|s| s.to_string_lossy().into_owned());
                print!(
                    "{}",
                    completion::generate_completion(sh.as_deref().unwrap_or("bash"))
                );
                return;
            }
            b"--gen-config-force" => gen_config_force = true,
            b"--gen-config" => {
                // The next argument is the target (even if it spells
                // the force flag); force is set if the flag appears
                // before or after it. The target stays an OsString so
                // non-UTF-8 paths write where the user pointed.
                let target = args
                    .next()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("~/.config/omnifetch/config.toml"));
                let force = gen_config_force
                    || target.as_os_str().as_bytes() == b"--gen-config-force"
                    || args.any(|a| a.as_bytes() == b"--gen-config-force");
                tui::run_generator(&target, force);
                return;
            }
            b"-l" | b"--logo" => {
                if let Some(val) = args.next() {
                    custom_logo = Some(val.to_string_lossy().into_owned());
                }
            }
            b"--logo-mini" => logo_mini = true,
            b"--logo-top" => logo_top = true,
            b"-i" | b"--image" => {
                let Some(val) = args.next().filter(|arg| !arg.as_bytes().starts_with(b"-")) else {
                    eprintln!("omnifetch: --image requires a path");
                    std::process::exit(2);
                };
                image_arg = Some(PathBuf::from(val));
            }
            b"--image-cols" | b"--image-rows" => {
                let is_cols = arg.as_bytes() == b"--image-cols";
                let (flag, max) = if is_cols {
                    ("--image-cols", crate::ui::image::MAX_COLS)
                } else {
                    ("--image-rows", crate::ui::image::MAX_ROWS)
                };
                let size = args
                    .next()
                    .and_then(|val| val.to_str().and_then(|s| s.parse::<usize>().ok()))
                    .filter(|n| (1..=max).contains(n));
                let Some(size) = size else {
                    eprintln!("omnifetch: {flag} requires an integer in 1..={max}");
                    std::process::exit(2);
                };
                if is_cols {
                    image_cols_arg = Some(size);
                } else {
                    image_rows_arg = Some(size);
                }
            }
            b"--image-protocol" => {
                let choice = args
                    .next()
                    .and_then(|val| val.to_str().map(str::to_owned))
                    .and_then(|s| crate::ui::image::ProtocolChoice::parse(&s));
                let Some(choice) = choice else {
                    eprintln!(
                        "omnifetch: --image-protocol must be auto, kitty, iterm2, or none \
                         (sixel is not supported: it needs an image decoder)"
                    );
                    std::process::exit(2);
                };
                image_protocol_arg = Some(choice);
            }
            b"--border" => border = true,
            b"--border-title" => {
                if let Some(val) = args.next() {
                    border_title_align = Some(val.to_string_lossy().into_owned());
                }
            }
            b"--nerd" => nerd = true,
            b"--nerd-only" => nerd_only = true,
            b"--key-language" => {
                let language = args
                    .next()
                    .and_then(|val| val.to_str().map(str::to_owned))
                    .and_then(|text| config::KeyLanguage::parse(&text));
                let Some(language) = language else {
                    eprintln!("omnifetch: --key-language must be en, ru, or auto");
                    std::process::exit(2);
                };
                key_language_arg = Some(language);
            }
            b"-j" | b"--json" => json_mode = true,
            b"--export" => {
                if let Some(val) = args.next() {
                    export_target = Some(PathBuf::from(val));
                }
            }
            b"--no-color" => no_color = true,
            b"--privacy" => privacy_arg = Some(true),
            b"--no-privacy" => privacy_arg = Some(false),
            b"-T" | b"--timing" => timing = true,
            b"--no-cache" => no_cache = true,
            b"--show-errors" => show_errors = true,
            b"-t" | b"--theme" => {
                if let Some(val) = args.next() {
                    theme_arg = Some(val.to_string_lossy().into_owned());
                }
            }
            b"--gradient" => {
                if let Some(val) = args.next() {
                    gradient_arg = Some(val.to_string_lossy().into_owned());
                }
            }
            b"-f" | b"--fast" => fast_mode = true,
            b"-a" | b"--all" => all_mode = true,
            b"-p" | b"--preset" => {
                if let Some(val) = args.next() {
                    preset_arg = Some(val.to_string_lossy().into_owned());
                }
            }
            b"-m" | b"--modules" => {
                if let Some(val) = args.next() {
                    modules_arg = Some(
                        module_ids(val.as_bytes())
                            .map(|id| String::from_utf8_lossy(id).to_ascii_lowercase())
                            .collect(),
                    );
                }
            }
            b"--exclude" => {
                let Some(list) = args.next().filter(|arg| !arg.as_bytes().starts_with(b"-")) else {
                    eprintln!("omnifetch: --exclude requires a list of module IDs");
                    std::process::exit(2);
                };
                let mut ids = module_ids(list.as_bytes()).peekable();
                if ids.peek().is_none() {
                    eprintln!("omnifetch: --exclude requires a list of module IDs");
                    std::process::exit(2);
                }
                for id in ids {
                    let id = String::from_utf8_lossy(id);
                    let Some(module) = find_module(&id) else {
                        eprintln!("omnifetch: --exclude: unknown module '{id}'");
                        std::process::exit(2);
                    };
                    excluded.push(module.id);
                }
            }
            b"--check-config" => check_config = true,
            b"--network" => network_enabled = true,
            b"--git" => git_enabled = true,
            b"--quotes-file" => {
                if let Some(val) = args.next() {
                    quotes_file = Some(PathBuf::from(val));
                }
            }
            b"-c" | b"--config" => {
                let Some(val) = args.next().filter(|arg| !arg.as_bytes().starts_with(b"-")) else {
                    eprintln!("omnifetch: --config requires a path");
                    std::process::exit(2);
                };
                custom_config = Some(PathBuf::from(val));
            }
            _ => {}
        }
    }

    if check_config {
        let outcome = config::check_config(custom_config.as_deref());
        // Always name the file that was actually checked (or say
        // honestly that defaults apply), whatever the outcome;
        // warnings/errors and exit codes are unchanged.
        match &outcome.config_path {
            Some(path) => println!("Config file: {}", path.display()),
            None => println!("Config file: none (no config file found; built-in defaults)"),
        }
        for warning in &outcome.warnings {
            eprintln!("{warning}");
        }
        if outcome.errors.is_empty() {
            if let Some(message) = outcome.message {
                println!("{message}");
            }
        } else {
            for error in &outcome.errors {
                eprintln!("{error}");
            }
            std::process::exit(1);
        }
        return;
    }

    let clock = || timing.then(Instant::now);
    let started = clock();

    // Load config. An explicit --config that cannot be read is an error;
    // invalid values inside a readable config warn once and fall back.
    let (mut cfg, cfg_path) = match Config::load(custom_config.as_deref()) {
        Ok(loaded) => loaded,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    if let Some(first) = cfg.diagnostics.first() {
        let more = cfg.diagnostics.len() - 1;
        if more > 0 {
            eprintln!(
                "omnifetch: warning: invalid configuration: {first} (and {more} more); run --check-config for details"
            );
        } else {
            eprintln!(
                "omnifetch: warning: invalid configuration: {first}; run --check-config for details"
            );
        }
    }
    // Image logo: CLI beats config, like every other override. The
    // file itself is only touched at render time, and only for a
    // colour tty table (see below).
    let image_from_cli = image_arg.is_some();
    if image_cols_arg.is_some() {
        cfg.image_cols = image_cols_arg;
    }
    if image_rows_arg.is_some() {
        cfg.image_rows = image_rows_arg;
    }
    if let Some(choice) = image_protocol_arg {
        cfg.image_protocol = choice;
    }

    // Resolve the requested preset, if any. Only an explicit
    // request touches the user presets directory: `-p` (whose file
    // settings apply even alongside `-m`, which then only overrides
    // the module list) or `preset =` in the config. `--all` /
    // `--fast` always mean the built-ins, so they stay an escape
    // hatch when a user file shadows `all` / `minimal`. Priority:
    // CLI `-p` > `--all` > `--fast` > config `preset` > config
    // `fast` > config `modules`.
    let mut preset_modules: Option<Vec<String>> = None;
    let mut preset_explicit = false;
    let mut preset_files: Vec<PathBuf> = Vec::new();
    if let Some(name) = preset_arg.as_deref() {
        match presets::apply_preset(&mut cfg, name) {
            Ok(applied) => {
                preset_modules = applied.modules;
                preset_files = applied.files;
                preset_explicit = true;
            }
            Err(presets::PresetError::NotFound(name)) => {
                eprintln!(
                    "omnifetch: unknown preset `{name}` \
                     (no built-in and no user preset file; see --list-presets)"
                );
                std::process::exit(2);
            }
            Err(presets::PresetError::Invalid(message)) => {
                eprintln!("{message}");
                std::process::exit(2);
            }
        }
    } else if all_mode {
        preset_modules = builtin_preset_modules("all");
        preset_explicit = true;
    } else if fast_mode {
        preset_modules = builtin_preset_modules("minimal");
        preset_explicit = true;
    } else if modules_arg.is_none() {
        if let Some(name) = cfg.preset.clone() {
            // Config-sourced preset: soft failure, like other config
            // problems — warn and fall back to the config module list.
            match presets::apply_preset(&mut cfg, &name) {
                Ok(applied) => {
                    preset_modules = applied.modules;
                    preset_files = applied.files;
                    preset_explicit = true;
                }
                Err(presets::PresetError::NotFound(name)) => {
                    eprintln!(
                        "omnifetch: warning: unknown preset `{name}` in config; \
                         ignoring it (see --list-presets)"
                    );
                }
                Err(presets::PresetError::Invalid(message)) => {
                    eprintln!("omnifetch: warning: {message}; ignoring the preset");
                }
            }
        } else if cfg.fast {
            preset_modules = builtin_preset_modules("minimal");
            preset_explicit = true;
        }
    }

    // Apply CLI overrides (after any preset overlay, so flags win)
    if let Some(l) = custom_logo {
        cfg.logo = l;
    }
    if logo_mini {
        cfg.logo = "mini".to_string();
    }
    if border {
        cfg.border = true;
    }
    if let Some(al) = border_title_align {
        cfg.border_title_align = al;
    }
    if no_color {
        cfg.color = false;
    }
    if let Some(privacy) = privacy_arg {
        cfg.privacy = privacy;
    }

    // Size rendering ([units]) is process-wide: modules and the
    // template engine format through utils::format_bytes. Set it
    // once, after preset overlay and CLI overrides, before cache
    // lookups and prefetch workers collect anything. The cache
    // fingerprint covers the config and preset files, so changing
    // [units] invalidates cached formatted values.
    crate::utils::set_size_units(crate::utils::SizeUnits {
        si: cfg.units_si,
        ndigits: cfg.units_ndigits,
        space_before_unit: cfg.units_space_before_unit,
    });
    if show_errors {
        // CLI wins over `show_errors = false` in the config.
        cfg.show_errors = true;
    }
    if let Some(language) = key_language_arg {
        cfg.key_language = language;
    }

    // Select module set: -m > resolved preset > config modules.
    let use_config_or_preset = modules_arg.is_none();
    let (mut modules_to_run, explicit_selection) = select_modules(
        modules_arg,
        preset_modules,
        preset_explicit,
        git_enabled,
        &mut cfg,
    );
    if network_enabled && use_config_or_preset {
        for id in ["publicip", "weather"] {
            if !modules_to_run.iter().any(|module| module == id) {
                modules_to_run.push(id.to_string());
            }
        }
    }
    if !excluded.is_empty() {
        modules_to_run.retain(|id| !excluded.iter().any(|skip| id.eq_ignore_ascii_case(skip)));
    }
    if !network_enabled && explicit_selection && !cfg.show_errors {
        let gated: Vec<&str> = ["publicip", "weather"]
            .into_iter()
            .filter(|id| {
                modules_to_run.iter().any(|module| module == id) && !cfg.values.contains_key(*id)
            })
            .collect();
        if !gated.is_empty() {
            eprintln!(
                "omnifetch: warning: network module(s) {} require --network; skipping",
                gated.join(", ")
            );
        }
    }

    let needs_cache = modules_to_run
        .iter()
        .any(|id| !is_volatile(id) && !cfg.values.contains_key(id.as_str()));
    let cache_mode = if no_cache {
        CacheMode::NoCacheFlag
    } else if !cfg.cache {
        CacheMode::DisabledByConfig
    } else {
        CacheMode::Enabled
    };
    let cache_enabled = cfg.cache && !no_cache && needs_cache;
    let cache_started = clock();
    // No metadata is decoded at load; lookups decode it lazily only
    // for modules with a `[format]` template (and `os`), so there is
    // no meta-id set to build here, cache enabled or not.
    let config_files: Vec<&std::path::Path> = cfg_path
        .iter()
        .map(PathBuf::as_path)
        .chain(preset_files.iter().map(PathBuf::as_path))
        .collect();
    let mut cache = CacheManager::new_for_modules_with_files(
        cache_enabled,
        &config_files,
        Some(&modules_to_run),
    );
    let collection_started = clock();

    let Prefetch {
        mut pending,
        inline_top_workers,
        refresh_mask: prefetch_refresh_mask,
        net_on_failure,
        skip_reason: prefetch_skip_reason,
    } = prefetch(
        &modules_to_run,
        &cfg,
        &cache,
        network_enabled,
        cache_mode,
        timing,
    );
    let mut refresh_mask = prefetch_refresh_mask;
    let template_engine = TemplateEngine::new(cfg.bar_width, &cfg.bar_fill, &cfg.bar_empty)
        .with_bar_options(cfg.bar_yellow_at, cfg.bar_red_at, cfg.bar_mono, cfg.privacy);

    let ctx = CollectContext {
        is_network_enabled: network_enabled,
        values_override: &cfg.values,
        weather_ip: &cfg.weather_ip,
        weather_host: &cfg.weather_host,
        weather_location: &cfg.weather_location,
        weather_format: &cfg.weather_format,
        weather_imperial: cfg.weather_imperial,
        publicip_host: &cfg.publicip_host,
        publicip_fallback: &cfg.publicip_fallback,
        quotes_file: quotes_file.as_deref().and_then(|p| p.to_str()),
        top_workers: inline_top_workers,
        network_deadline: Instant::now()
            + Duration::from_millis(if cache_mode == CacheMode::NoCacheFlag {
                cfg.network_timeout_ms
            } else {
                cfg.network_foreground_timeout_ms
                    .min(cfg.network_timeout_ms)
            }),
        disk_folders: &cfg.disk_folders,
        disk_show_removable: cfg.disk_show_removable,
        disk_show_btrfs_subvolumes: cfg.disk_show_btrfs_subvolumes,
        // The OS-age variables cost one statx; only a template that
        // actually references them pays for it.
        disk_age_vars: cfg
            .format
            .get("disk")
            .is_some_and(|fmt| fmt.contains("create_time") || fmt.contains("age_days")),
        gpu_hide_integrated: cfg.gpu_hide_integrated,
        gpu_hide_discrete: cfg.gpu_hide_discrete,
    };

    let mut input_devices: Option<Option<String>> = None;

    // Key label language, resolved once. JSON keeps the historical
    // (English / [keys] / nerd) names byte for byte: it is a data
    // format, not a display, so `key_language` never reaches it.
    let key_labels_ru = !json_mode && cfg.key_language.is_ru();

    // Defer-join: a Running prefetch slot is parked in `deferred` and
    // inline modules keep collecting; deferred workers are joined, in
    // original order, once inline work runs out (or when a duplicate
    // of their ID shows up). Slots flush in module order, so output,
    // cache writes, unavailable and timings keep their old ordering.
    let mut collection = Collection::new(modules_to_run.len());
    let mut deferred: Vec<Deferred> = Vec::new();

    for (index, mod_id) in modules_to_run.iter().enumerate() {
        let mod_id = mod_id.as_str();
        let start_time = clock();
        let mod_info = find_module(mod_id);

        // Duplicate of a still-running prefetch: join it now so this
        // occurrence sees the same cache state as the old in-place
        // join left (fresh cache hit for packages/lm/network, fresh
        // re-collect for volatile top or with cache disabled).
        if let Some(position) = deferred.iter().position(|job| job.mod_id == mod_id) {
            // Join in order up to and including the duplicate's first
            // occurrence: joining it alone would leave its cache write
            // stuck behind an earlier deferred slot at flush time.
            for _ in 0..=position {
                collection.join_deferred(
                    &mut deferred,
                    0,
                    &mut cache,
                    cache_enabled,
                    explicit_selection,
                    git_enabled,
                    network_enabled,
                    &cfg,
                    &template_engine,
                    &mut refresh_mask,
                );
            }
        }

        // [keys] wins over the translation; nerd icons are kept.
        let key_label = if let Some(k) = cfg.keys.get(mod_id) {
            k.clone()
        } else if nerd_only {
            mod_info.map(|m| m.nerd_icon).unwrap_or("").to_string()
        } else if nerd {
            if let Some(m) = mod_info {
                format!(
                    "{} {}",
                    m.nerd_icon,
                    modules::key_labels::default_key(m, key_labels_ru)
                )
            } else {
                mod_id.to_string()
            }
        } else {
            mod_info
                .map(|m| modules::key_labels::default_key(m, key_labels_ru))
                .unwrap_or(mod_id)
                .to_string()
        };

        // Handle layout modules
        if mod_id == "break" {
            collection.place(
                index,
                Slot::output(ModuleOutput {
                    id: "break",
                    key: String::new(),
                    value: String::new(),
                    raw_data: HashMap::new(),
                }),
                &mut cache,
                cache_enabled,
            );
            continue;
        } else if mod_id == "separator" {
            collection.place(
                index,
                Slot::output(ModuleOutput {
                    id: "separator",
                    key: String::new(),
                    value: "─".repeat(24),
                    raw_data: HashMap::new(),
                }),
                &mut cache,
                cache_enabled,
            );
            continue;
        } else if mod_id == "colors" {
            let color_blocks = "\x1b[30m██\x1b[31m██\x1b[32m██\x1b[33m██\x1b[34m██\x1b[35m██\x1b[36m██\x1b[37m██\x1b[0m";
            collection.place(
                index,
                Slot::output(ModuleOutput {
                    id: "colors",
                    key: key_label.clone(),
                    value: color_blocks.to_string(),
                    raw_data: HashMap::new(),
                }),
                &mut cache,
                cache_enabled,
            );
            continue;
        } else if mod_id == "title" {
            let user = utils::env_string(c"USER").unwrap_or_else(|| "user".to_string());
            let host =
                utils::read_first_line("/etc/hostname").unwrap_or_else(|| "localhost".to_string());
            let fmt = cfg.format.get("title");
            // The FQDN lookup (/etc/hosts) and the GECOS lookup
            // (getpwuid) run only when actually requested: by
            // `title_fqdn`, or by a template naming the variable.
            // The default title pays neither.
            let fqdn = if cfg.title_fqdn || fmt.is_some_and(|fmt| fmt.contains("fqdn")) {
                resolve_fqdn(&host)
            } else {
                host.clone()
            };
            let host_display = if cfg.title_fqdn { &fqdn } else { &host };
            let mut vars = HashMap::new();
            vars.insert("user".to_string(), user.clone());
            vars.insert("username".to_string(), user.clone());
            vars.insert("short".to_string(), user.clone());
            vars.insert("host".to_string(), host_display.clone());
            vars.insert("hostname".to_string(), host_display.clone());
            vars.insert("short_host".to_string(), short_host(&host).to_string());
            vars.insert("fqdn".to_string(), fqdn.clone());
            if fmt.is_some() {
                vars.insert("user_id".to_string(), unsafe { libc::getuid() }.to_string());
                if fmt.is_some_and(|fmt| fmt.contains("full_user_name")) {
                    vars.insert(
                        "full_user_name".to_string(),
                        gecos_full_name(utils::passwd_entry().gecos.as_deref(), &user),
                    );
                }
            }
            if cfg.privacy {
                let mut masked = format!("{user}@{host}");
                privacy::mask_module("title", &mut masked, &mut vars);
            }
            let title_text = if let Some(fmt) = fmt {
                template_engine.render(fmt, &vars)
            } else if cfg.privacy {
                format!("{}@{}", privacy::MASK, privacy::MASK)
            } else {
                format!("{}@{}", user, host_display)
            };
            collection.place(
                index,
                Slot::output(ModuleOutput {
                    id: "title",
                    key: String::new(),
                    value: title_text,
                    raw_data: vars,
                }),
                &mut cache,
                cache_enabled,
            );
            continue;
        } else if mod_id == "custom" || mod_id == "command" {
            let spec = if mod_id == "custom" {
                cfg.format
                    .get(mod_id)
                    .or_else(|| cfg.values.get(mod_id))
                    .cloned()
                    .unwrap_or_default()
            } else {
                cfg.format.get(mod_id).cloned().unwrap_or_default()
            };
            if spec.trim().is_empty() {
                let mut slot = Slot::empty();
                if explicit_selection {
                    slot.unavailable = Some(if mod_id == "custom" {
                        "custom"
                    } else {
                        "command"
                    });
                }
                if cfg.show_errors {
                    slot.error = Some((
                        mod_id,
                        empty_module_reason(mod_id, mod_info, network_enabled),
                    ));
                }
                collection.place(index, slot, &mut cache, cache_enabled);
                continue;
            }
            let mut vars = HashMap::new();
            let value = if mod_id == "custom" {
                template_engine.render(&spec, &vars)
            } else {
                match std::process::Command::new("/bin/sh")
                    .arg("-c")
                    .arg(&spec)
                    .output()
                {
                    Ok(out) => String::from_utf8_lossy(&out.stdout).trim_end().to_string(),
                    Err(_) => String::new(),
                }
            };
            vars.insert("val".to_string(), value.clone());
            vars.insert("value".to_string(), value.clone());
            let mut slot = Slot::output(ModuleOutput {
                id: if mod_id == "custom" {
                    "custom"
                } else {
                    "command"
                },
                key: key_label,
                value,
                raw_data: vars,
            });
            slot.timing = start_time.map(|st| (mod_id, st.elapsed()));
            collection.place(index, slot, &mut cache, cache_enabled);
            continue;
        }

        // Check cache first (volatile metrics are always fresh; slow ones use the
        // session cache, with the TTLs from AGENTS.md for network and packages).
        let volatile = is_volatile(mod_id);
        let needs_vars = mod_id == "os" || cfg.format.contains_key(mod_id);
        // Volatile modules are never cached, so the default table can
        // skip template variables. Cacheable collectors still fill them
        // on a miss: the cache stores metadata for later `[format]` /
        // privacy runs. Privacy also needs vars to scrub secrets.
        let collect_vars = needs_vars || !volatile || cfg.privacy;
        let prefetch_idx = PREFETCH_IDS.iter().position(|&id| id == mod_id);
        let job = prefetch_idx.and_then(|i| pending[i].take());
        let (collected, worker_time, cache_miss, net_failure, reason) = match job {
            Some(Prefetched::Cached(fetched)) => {
                (Some(fetched), Some(Duration::ZERO), false, None, None)
            }
            Some(Prefetched::Skipped) => (
                None,
                Some(Duration::ZERO),
                false,
                None,
                prefetch_idx
                    .and_then(|i| prefetch_skip_reason[i])
                    .map(std::borrow::Cow::Borrowed),
            ),
            Some(Prefetched::Running(job)) => {
                deferred.push(Deferred {
                    index,
                    mod_id,
                    key_label,
                    mod_info,
                    job,
                    volatile,
                    timing,
                    net_on_failure: prefetch_idx.and_then(|i| net_on_failure[i]),
                });
                continue;
            }
            None if volatile => {
                modules::set_collect_needs_vars(collect_vars);
                let result = modules::collect_module_data_with_input_devices(
                    mod_id,
                    &ctx,
                    &mut input_devices,
                )
                .map(|(val, raw)| Fetched::Full(val, raw));
                modules::set_collect_needs_vars(true);
                (result, None, false, None, None)
            }
            // Network module without a prefetch job (single-module
            // run, `command` present, duplicate, spawn failure):
            // the same stale-while-revalidate plan, inline.
            None if matches!(mod_id, "publicip" | "weather")
                && !cfg.values.contains_key(mod_id) =>
            {
                let fetched_age = if needs_vars {
                    cache
                        .get_full_any_age_at(Some(index), mod_id)
                        .map(|(val, raw, age)| (Fetched::Full(val, raw), age))
                } else {
                    cache
                        .get_value_any_age_at(Some(index), mod_id)
                        .map(|(val, age)| (Fetched::Value(val.to_string()), age))
                };
                let plan = plan_network(NetworkPlanInput {
                    network_enabled,
                    cache_mode,
                    has_override: false,
                    positive_age: fetched_age.as_ref().map(|(_, age)| *age),
                    negative_age: cache.entry_age_at(None, refresh::negative_marker(mod_id)),
                    attempt_age: cache.entry_age_at(None, refresh::attempt_marker(mod_id)),
                });
                match plan {
                    NetworkPlan::Fresh | NetworkPlan::StaleNoRefresh => (
                        fetched_age.map(|(fetched, _)| fetched),
                        None,
                        false,
                        None,
                        None,
                    ),
                    NetworkPlan::StaleRefresh => {
                        refresh_mask |= refresh::module_bit(mod_id);
                        (
                            fetched_age.map(|(fetched, _)| fetched),
                            None,
                            false,
                            None,
                            None,
                        )
                    }
                    NetworkPlan::SkipNegative | NetworkPlan::Gated => {
                        let reason = cfg.show_errors.then_some({
                            std::borrow::Cow::Borrowed(match plan {
                                NetworkPlan::Gated => NETWORK_GATED_REASON,
                                _ => NETWORK_NEGATIVE_REASON,
                            })
                        });
                        (None, None, false, None, reason)
                    }
                    NetworkPlan::ColdForeground { refresh_on_failure } => {
                        modules::set_collect_needs_vars(collect_vars);
                        let result = modules::collect_module_data_with_input_devices(
                            mod_id,
                            &ctx,
                            &mut input_devices,
                        )
                        .map(|(val, raw)| Fetched::Full(val, raw));
                        modules::set_collect_needs_vars(true);
                        let failure = refresh_on_failure.then(|| {
                            (
                                refresh::negative_marker(mod_id),
                                refresh::module_bit(mod_id),
                            )
                        });
                        (result, None, true, failure, None)
                    }
                    NetworkPlan::LongForeground => {
                        modules::set_collect_needs_vars(collect_vars);
                        let result = modules::collect_module_data_with_input_devices(
                            mod_id,
                            &ctx,
                            &mut input_devices,
                        )
                        .map(|(val, raw)| Fetched::Full(val, raw));
                        modules::set_collect_needs_vars(true);
                        (result, None, false, None, None)
                    }
                    NetworkPlan::Override => unreachable!(),
                }
            }
            None => {
                // Only clone the metadata map when a template (or the `os`
                // module's distro id) actually needs it.
                let cached = if needs_vars {
                    cache
                        .get_at(Some(index), mod_id, cache_ttl(mod_id))
                        .map(|(val, raw)| Fetched::Full(val, raw))
                } else {
                    cache
                        .get_value_at(Some(index), mod_id, cache_ttl(mod_id))
                        .map(|val| Fetched::Value(val.to_string()))
                };
                match cached {
                    Some(entry) => (Some(entry), None, false, None, None),
                    None if negative_cache_ttl(mod_id)
                        .is_some_and(|ttl| cache.negative_fresh_at(Some(index), mod_id, ttl)) =>
                    {
                        let reason = cfg.show_errors.then(|| {
                            std::borrow::Cow::Owned(format!(
                                "skipped: negative cache entry is still fresh (TTL {}s); --no-cache rechecks now",
                                negative_cache_ttl(mod_id).unwrap_or(0)
                            ))
                        });
                        (None, None, false, None, reason)
                    }
                    None => {
                        modules::set_collect_needs_vars(collect_vars);
                        let result = modules::collect_module_data_with_input_devices(
                            mod_id,
                            &ctx,
                            &mut input_devices,
                        )
                        .map(|(val, raw)| Fetched::Full(val, raw));
                        modules::set_collect_needs_vars(true);
                        (result, None, true, None, None)
                    }
                }
            }
        };
        let elapsed = start_time.map(|st| worker_time.unwrap_or_else(|| st.elapsed()));
        let mut slot = resolve_slot(
            mod_id,
            mod_info,
            key_label,
            collected,
            cache_miss,
            elapsed,
            explicit_selection,
            git_enabled,
            network_enabled,
            &cfg,
            &template_engine,
            reason,
        );
        if slot.output.is_none()
            && let Some((marker, bit)) = net_failure
        {
            slot.cache_negative = Some(marker);
            refresh_mask |= bit;
        }
        collection.place(index, slot, &mut cache, cache_enabled);
    }

    // Inline work is done: join deferred workers in original order.
    while !deferred.is_empty() {
        collection.join_deferred(
            &mut deferred,
            0,
            &mut cache,
            cache_enabled,
            explicit_selection,
            git_enabled,
            network_enabled,
            &cfg,
            &template_engine,
            &mut refresh_mask,
        );
    }
    let Collection {
        output_items,
        unavailable,
        errors,
        distro_id,
        ..
    } = collection;

    let collection_finished = clock();
    if timing {
        flush_timing();
    }
    // Stale-while-revalidate: claim per-module refresh locks, stamp
    // the attempt markers, save, then spawn the detached refresh.
    // All workers have joined by now, so the fork is safe; the
    // refresh runs parallel to rendering and outlives this process.
    let mut claimed_mask = 0u8;
    let mut lock_fds: Vec<i32> = Vec::new();
    if refresh_mask != 0 && cache_enabled {
        for id in ["publicip", "weather"] {
            if refresh_mask & refresh::module_bit(id) != 0
                && let Some(fd) = cache::claim_refresh_lock(id)
            {
                claimed_mask |= refresh::module_bit(id);
                lock_fds.push(fd);
                cache.set_negative(refresh::attempt_marker(id));
            }
        }
    }
    cache.save();
    if claimed_mask != 0 {
        refresh::spawn_detached(
            claimed_mask,
            cfg_path.as_deref(),
            &preset_files,
            cfg.network_timeout_ms,
            &lock_fds,
        );
        for fd in lock_fds {
            unsafe { libc::close(fd) };
        }
    }
    let cache_saved = clock();
    if cfg.show_errors {
        // Per-module explanations replace the once-per-boot generic
        // warning; stderr only, stdout stays byte-identical.
        for (id, reason) in &errors {
            eprintln!("omnifetch: module '{id}': {reason}");
        }
    } else if !unavailable.is_empty() {
        cache.warn_unavailable(&unavailable);
    }

    let render_started = clock();
    let mut renderer = Renderer::new(&cfg, theme_arg.as_deref(), gradient_arg.as_deref());
    renderer.logo_top = logo_top;
    renderer.nerd_only = nerd_only;

    // Terminal width for the narrow-terminal logo downgrade and
    // `disable_linewrap` clipping: one TIOCGWINSZ ioctl, and only
    // when the plain table may show an ASCII logo or clipping was
    // requested. JSON, export, `logo = none` and a border-suppressed
    // side logo never pay for it; a pipe answers ENOTTY and renders
    // exactly as before.
    let top_logo = logo_top || cfg.logo == "top";
    let ascii_logo_may_show = (cfg.logo != "none" || image_from_cli) && (!cfg.border || top_logo);
    if export_target.is_none() && !json_mode && (cfg.disable_linewrap || ascii_logo_may_show) {
        renderer.terminal_width = ui::renderer::terminal_width();
    }

    // Image logo, only for the plain table on a colour tty: JSON and
    // export never see image escapes, and neither do pipes or
    // NO_COLOR runs. The layout rules mirror the ASCII logo (a side
    // logo is suppressed by the border, `logo = none` hides a config
    // image; an explicit `--image` overrides `logo = none`). When no
    // image is configured this whole block is one `is_none` check:
    // no env lookups, no isatty, no file reads on the default path.
    let image_path = image_arg
        .as_deref()
        .or_else(|| cfg.image.as_deref().map(std::path::Path::new));
    if let Some(path) = image_path {
        let top = logo_top || cfg.logo == "top";
        let layout_shows_logo = (!cfg.border || top) && (cfg.logo != "none" || image_from_cli);
        if export_target.is_none() && !json_mode && layout_shows_logo {
            match crate::ui::image::prepare(
                path,
                cfg.image_cols,
                cfg.image_rows,
                cfg.image_protocol,
                crate::ui::image::stdout_is_tty(),
                renderer.no_color,
            ) {
                Ok(image) => renderer.image = image,
                Err(err) => {
                    eprintln!("omnifetch: warning: {err}; using the ASCII logo");
                }
            }
        }
    }

    if let Some(target) = export_target {
        // Export strips ANSI anyway; rendering without colour produces
        // the same stripped text without building styled lines first.
        renderer.disable_color();
        let mut rendered = String::with_capacity(output_items.len() * 96 + 2048);
        renderer.write_table(&mut rendered, &distro_id, &output_items);
        let target_bytes = target.as_os_str().as_bytes();
        let content = if target_bytes.ends_with(b".html") || target_bytes == b"html" {
            export::export_html(&rendered)
        } else {
            export::export_svg(&rendered)
        };

        if target_bytes == b"svg" || target_bytes == b"html" {
            print!("{}", content);
        } else if let Err(e) = std::fs::write(&target, content) {
            eprintln!("Failed to write export to {}: {}", target.display(), e);
        } else {
            if cfg.privacy {
                println!(
                    "Exported output to {}",
                    privacy::scrub_text(&target.display().to_string())
                );
            } else {
                println!("Exported output to {}", target.display());
            }
        }
    } else if json_mode {
        renderer.print_json(&output_items);
    } else {
        renderer.print_table(&distro_id, &output_items);
    }

    if let (
        Some(started),
        Some(cache_started),
        Some(collection_started),
        Some(collection_finished),
        Some(cache_saved),
        Some(render_started),
    ) = (
        started,
        cache_started,
        collection_started,
        collection_finished,
        cache_saved,
        render_started,
    ) {
        let finished = Instant::now();
        print_time(
            "<cache>",
            (collection_started - cache_started) + (cache_saved - collection_finished),
        );
        print_time("<collection>", collection_finished - collection_started);
        print_time("<render>", finished - render_started);
        print_time("<total>", finished - started);
        flush_timing();
    }
    if allocator::STATS_ENABLED {
        let (allocs, high_water, fallbacks, fallback_bytes) = allocator::stats(&GLOBAL_ALLOC);
        eprintln!(
            "alloc-stats: allocs={allocs} arena_high_water={high_water} fallbacks={fallbacks} fallback_bytes={fallback_bytes}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(text: &str) -> Config {
        Config::parse(text)
    }

    #[test]
    fn resolved_preset_modules_beat_config_modules() {
        // Resolution priority (CLI `-p` > `--all` > `--fast` > config
        // `preset` > config `fast`) happens before selection; here
        // the resolved list must beat config `modules`, and `-m`
        // must beat both.
        let mut cfg = config("preset = minimal\nmodules = [os]\n");
        let (mods, explicit) =
            select_modules(None, builtin_preset_modules("all"), true, false, &mut cfg);
        assert!(explicit);
        assert!(mods.len() > 50, "--all must beat config preset: {mods:?}");

        let mut cfg = config("preset = detailed\n");
        let (mods, _) = select_modules(
            None,
            builtin_preset_modules("minimal"),
            true,
            false,
            &mut cfg,
        );
        assert_eq!(
            mods,
            ["title", "separator", "os", "kernel", "uptime", "memory"]
        );

        let mut cfg = config("preset = minimal\nmodules = [os]\n");
        let (mods, _) = select_modules(
            Some(vec!["disk".into()]),
            builtin_preset_modules("pfetch"),
            true,
            false,
            &mut cfg,
        );
        assert_eq!(mods, ["disk"]);
    }

    #[test]
    fn settings_only_preset_and_config_modules_order() {
        // A settings-only user preset resolves to no module list:
        // the config list stands, still marked explicit.
        let mut cfg = config("modules = [os, disk]\n");
        let (mods, explicit) = select_modules(None, None, true, false, &mut cfg);
        assert_eq!(mods, ["os", "disk"]);
        assert!(explicit);

        // No preset at all: config modules, explicitness as parsed.
        let mut cfg = config("modules = [os, disk]\n");
        let (mods, explicit) = select_modules(None, None, false, false, &mut cfg);
        assert_eq!(mods, ["os", "disk"]);
        assert!(explicit);

        // An unknown config preset resolves to nothing (warned about
        // by the caller) and falls back to the config module list.
        let mut cfg = config("preset = imaginary\nmodules = [os]\n");
        let (mods, _) = select_modules(None, None, false, false, &mut cfg);
        assert_eq!(mods, ["os"]);
    }

    #[test]
    fn locale_is_never_cached() {
        // Locale is purely env-derived (LC_ALL/LC_MESSAGES/LANG); a
        // cached value from a run under a different environment must
        // never be served. cache_ttl() == None means "no expiry", so
        // volatile is the only correct classification.
        assert!(is_volatile("locale"));
    }

    #[test]
    fn network_plan_stale_while_revalidate() {
        let plan = |network: bool,
                    mode: CacheMode,
                    positive: Option<u64>,
                    negative: Option<u64>,
                    attempt: Option<u64>| {
            plan_network(NetworkPlanInput {
                network_enabled: network,
                cache_mode: mode,
                has_override: false,
                positive_age: positive,
                negative_age: negative,
                attempt_age: attempt,
            })
        };
        use CacheMode::*;
        use NetworkPlan::*;
        // Fresh cache: shown with or without --network, no refresh.
        assert_eq!(plan(true, Enabled, Some(3600), None, None), Fresh);
        assert_eq!(plan(false, Enabled, Some(10), None, None), Fresh);
        // Stale: shown + background refresh; markers suppress it.
        assert_eq!(plan(true, Enabled, Some(3601), None, None), StaleRefresh);
        assert_eq!(
            plan(true, Enabled, Some(99999), Some(61), Some(31)),
            StaleRefresh
        );
        assert_eq!(
            plan(true, Enabled, Some(99999), Some(60), None),
            StaleNoRefresh
        );
        assert_eq!(
            plan(true, Enabled, Some(99999), None, Some(30)),
            StaleNoRefresh
        );
        // Stale without --network: gated, no traffic.
        assert_eq!(plan(false, Enabled, Some(99999), None, None), Gated);
        assert_eq!(plan(false, Enabled, None, None, None), Gated);
        // Cold: short foreground; fresh negative marker skips.
        assert_eq!(
            plan(true, Enabled, None, None, None),
            ColdForeground {
                refresh_on_failure: true
            }
        );
        assert_eq!(plan(true, Enabled, None, Some(60), None), SkipNegative);
        assert_eq!(
            plan(true, Enabled, None, Some(61), None),
            ColdForeground {
                refresh_on_failure: true
            }
        );
        // Explicit --network --no-cache waits with the long budget,
        // even if a stale value exists.
        assert_eq!(plan(true, NoCacheFlag, None, None, None), LongForeground);
        assert_eq!(
            plan(true, NoCacheFlag, Some(99999), None, None),
            LongForeground
        );
        // cache = false: short foreground, no background, no markers.
        assert_eq!(
            plan(true, DisabledByConfig, None, None, None),
            ColdForeground {
                refresh_on_failure: false
            }
        );
        assert_eq!(
            plan(true, DisabledByConfig, Some(99999), None, None),
            ColdForeground {
                refresh_on_failure: false
            }
        );
        // [values] override wins over everything.
        assert_eq!(
            plan_network(NetworkPlanInput {
                network_enabled: false,
                cache_mode: Enabled,
                has_override: true,
                positive_age: None,
                negative_age: None,
                attempt_age: None,
            }),
            Override
        );
    }

    #[test]
    fn privacy_masks_output_but_cache_keeps_real_values() {
        let cfg = config("privacy = true\n[format]\nhost = \"{name} S/N {serial}\"\n");
        let engine = TemplateEngine::default().with_bar_options(60, 85, false, true);
        let vars: HashMap<String, String> = [
            ("name".to_string(), "Latitude".to_string()),
            ("serial".to_string(), "ABC123XYZ".to_string()),
        ]
        .into_iter()
        .collect();
        let slot = resolve_slot(
            "host",
            find_module("host"),
            "Host".into(),
            Some(Fetched::Full("Latitude".into(), vars)),
            true,
            None,
            false,
            false,
            false,
            &cfg,
            &engine,
            None,
        );
        let output = slot.output.expect("host output");
        assert_eq!(output.value, "Latitude S/N ***");
        assert_eq!(output.raw_data["serial"], "***");
        // The cache write captured the real value/vars: a later
        // non-privacy run must see the serial, not the mask.
        let (_, cached_value, cached_vars) = slot.cache_set.expect("cache write");
        assert_eq!(cached_value, "Latitude");
        assert_eq!(cached_vars["serial"], "ABC123XYZ");

        // Table, JSON and HTML/SVG export all see only the mask.
        let cfg = config("logo = none\ncolor = false\nprivacy = true\n");
        let renderer = Renderer::new(&cfg, None, None);
        let items = vec![output];
        let mut table = String::new();
        renderer.write_table(&mut table, "ubuntu", &items);
        let mut json = String::new();
        renderer.write_json(&mut json, &items);
        for rendered in [
            export::export_html(&table),
            export::export_svg(&table),
            table,
            json,
        ] {
            assert!(rendered.contains("***"), "{rendered}");
            assert!(!rendered.contains("ABC123XYZ"), "{rendered}");
        }

        // [values] overrides are user-authored and stay unmasked.
        let cfg = config("privacy = true\n[values]\npublicip = \"203.0.113.7\"\n");
        let slot = resolve_slot(
            "publicip",
            find_module("publicip"),
            "Public IP".into(),
            Some(Fetched::Full(
                "203.0.113.7".into(),
                [("ip".to_string(), "203.0.113.7".to_string())]
                    .into_iter()
                    .collect(),
            )),
            false,
            None,
            false,
            false,
            true,
            &cfg,
            &engine,
            None,
        );
        assert_eq!(slot.output.expect("output").value, "203.0.113.7");
    }

    #[test]
    fn network_timeouts_parse_and_validate() {
        let cfg = config("[network]\ntimeout_ms = 2000\nforeground_timeout_ms = 300\n");
        assert_eq!(cfg.network_timeout_ms, 2000);
        assert_eq!(cfg.network_foreground_timeout_ms, 300);
        assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);

        let cfg = config("[network]\ntimeout_ms = 5\n");
        assert_eq!(cfg.network_timeout_ms, 1500, "out of range keeps default");
        assert!(!cfg.diagnostics.is_empty());

        let cfg = config("[network]\ntimeout_ms = \"2000\"\n");
        assert_eq!(cfg.network_timeout_ms, 1500, "quoted keeps default");
        assert!(!cfg.diagnostics.is_empty());

        let cfg = config("");
        assert_eq!(cfg.network_timeout_ms, 1500);
        assert_eq!(cfg.network_foreground_timeout_ms, 150);
    }

    #[test]
    fn units_parse_and_validate() {
        let cfg = config("[units]\nbinary_prefix = si\nndigits = 1\nspace_before_unit = false\n");
        assert!(cfg.units_si);
        assert_eq!(cfg.units_ndigits, Some(1));
        assert!(!cfg.units_space_before_unit);
        assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);

        let cfg = config("");
        assert!(!cfg.units_si);
        assert_eq!(cfg.units_ndigits, None, "unset keeps built-in precision");
        assert!(cfg.units_space_before_unit);

        let cfg = config("[units]\nbinary_prefix = jedec\n");
        assert!(!cfg.units_si, "invalid value keeps default");
        assert!(!cfg.diagnostics.is_empty());

        let cfg = config("[units]\nndigits = 9\n");
        assert_eq!(cfg.units_ndigits, None, "out of range keeps unset");
        assert!(!cfg.diagnostics.is_empty());

        let cfg = config("[units]\nndigits = \"2\"\n");
        assert_eq!(cfg.units_ndigits, None, "quoted keeps unset");
        assert!(!cfg.diagnostics.is_empty());

        let cfg = config("[units]\ntypo = 1\n");
        assert!(
            !cfg.diagnostics.is_empty(),
            "unknown [units] key is an error"
        );
    }

    #[test]
    fn show_errors_reasons_cover_unknown_gated_and_hints() {
        assert!(empty_module_reason("nosuch", None, false).contains("unknown module"));
        assert_eq!(
            empty_module_reason("weather", find_module("weather"), false),
            NETWORK_GATED_REASON
        );
        assert!(empty_module_reason("weather", find_module("weather"), true).contains("timed out"));
        assert!(empty_module_reason("editor", find_module("editor"), false).contains("$EDITOR"));
        assert!(
            empty_module_reason("battery", find_module("battery"), false).contains("not present")
        );
        // No doubled spaces from string continuations.
        for id in ["gpu", "disk", "battery"] {
            assert!(!empty_module_reason(id, find_module(id), false).contains("  "));
        }
        assert!(!NETWORK_NEGATIVE_REASON.contains("  "));
    }

    #[test]
    fn resolve_slot_only_explains_when_show_errors() {
        let engine = TemplateEngine::new(16, "#", " ");
        let resolve = |cfg: &Config| {
            resolve_slot(
                "battery",
                find_module("battery"),
                "Battery".into(),
                None,
                true,
                None,
                true,
                false,
                false,
                cfg,
                &engine,
                None,
            )
        };
        assert!(resolve(&config("")).error.is_none());
        let slot = resolve(&config("show_errors = true\n"));
        let (id, reason) = slot.error.expect("explained");
        assert_eq!(id, "battery");
        assert!(reason.contains("not present"), "{reason}");
        // A skip-site reason wins over the generic one.
        let slot = resolve_slot(
            "gpu",
            find_module("gpu"),
            "GPU".into(),
            None,
            false,
            None,
            true,
            false,
            false,
            &config("show_errors = true\n"),
            &engine,
            Some("skipped: negative cache".into()),
        );
        assert_eq!(slot.error.unwrap().1, "skipped: negative cache");
    }

    #[test]
    fn title_host_and_gecos_helpers() {
        assert_eq!(short_host("box.example.com"), "box");
        assert_eq!(short_host("box"), "box");
        let hosts =
            "127.0.0.1 localhost\n192.168.1.5 box.example.com box # home\n::1 ip6-localhost\n";
        assert_eq!(
            fqdn_from_hosts("box", hosts).as_deref(),
            Some("box.example.com")
        );
        assert_eq!(fqdn_from_hosts("localhost", hosts), None);
        assert_eq!(fqdn_from_hosts("other", hosts), None);
        assert_eq!(
            gecos_full_name(Some("Ryan Lotkh,,,,"), "ryan"),
            "Ryan Lotkh"
        );
        assert_eq!(gecos_full_name(Some(""), "ryan"), "ryan");
        assert_eq!(gecos_full_name(None, "ryan"), "ryan");
    }

    #[test]
    fn device_and_title_config_keys_parse() {
        let cfg = config(
            "show_errors = true\ndisk_folders = [\"/\", \"/home/\", \"/\"]\ndisk_show_removable = false\ndisk_show_btrfs_subvolumes = true\ngpu_hide_integrated = true\ntitle_fqdn = true\n[style]\ntitle_user_color = red\ntitle_at_color = \"#112233\"\n",
        );
        assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);
        assert!(cfg.show_errors);
        assert_eq!(cfg.disk_folders, ["/", "/home"]);
        assert!(!cfg.disk_show_removable);
        assert!(cfg.disk_show_btrfs_subvolumes);
        assert!(cfg.gpu_hide_integrated);
        assert!(!cfg.gpu_hide_discrete);
        assert!(cfg.title_fqdn);
        assert_eq!(cfg.title_user_color.as_deref(), Some("red"));
        assert_eq!(cfg.title_at_color.as_deref(), Some("#112233"));
        assert_eq!(cfg.title_host_color, None);

        // Defaults are the historical behaviour.
        let cfg = config("");
        assert!(!cfg.show_errors && cfg.disk_folders.is_empty());
        assert!(cfg.disk_show_removable && !cfg.disk_show_btrfs_subvolumes);
        assert!(!cfg.gpu_hide_integrated && !cfg.gpu_hide_discrete && !cfg.title_fqdn);

        // Invalid values are diagnosed, not silently accepted.
        let cfg = config("disk_folders = [\"relative\"]\ntitle_fqdn = yes\n");
        assert_eq!(cfg.diagnostics.len(), 2, "{:?}", cfg.diagnostics);
        assert!(cfg.disk_folders.is_empty());
    }
}
