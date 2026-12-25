use super::content;
use super::detail;
use super::hardware;
use super::network;
use super::peripherals;
use super::system;
use super::visual;

use std::cell::Cell;
use std::collections::HashMap;

thread_local! {
    /// Default `true` so unit tests that call `collect()` still see
    /// template variables. `main` clears it for modules whose output
    /// is printed as-is, skipping HashMap fills on the hot path.
    static COLLECT_NEEDS_VARS: Cell<bool> = const { Cell::new(true) };
}

pub fn set_collect_needs_vars(needs: bool) {
    COLLECT_NEEDS_VARS.with(|flag| flag.set(needs));
}

pub fn collect_needs_vars() -> bool {
    COLLECT_NEEDS_VARS.with(|flag| flag.get())
}

pub struct CollectContext<'a> {
    pub is_network_enabled: bool,
    pub values_override: &'a crate::utils::FastMap<String, String>,
    pub weather_ip: &'a str,
    pub weather_host: &'a str,
    pub weather_location: &'a str,
    pub weather_format: &'a str,
    pub weather_imperial: bool,
    pub publicip_host: &'a str,
    pub publicip_fallback: &'a str,
    pub quotes_file: Option<&'a str>,
    /// Extra worker threads `top` may spawn beyond the calling thread,
    /// from the process-wide affinity budget after prefetch threads
    /// have been charged against it (see `utils::local_worker_budget`).
    pub top_workers: usize,
    /// Wall-clock deadline for inline network collectors, chosen by
    /// main's stale-while-revalidate plan (short foreground budget,
    /// or the long budget for explicit `--network --no-cache`).
    pub network_deadline: std::time::Instant,
    /// Device selection (`disk_folders` & friends, `gpu_hide_*`).
    pub disk_folders: &'a [String],
    pub disk_show_removable: bool,
    pub disk_show_btrfs_subvolumes: bool,
    /// A `[format] disk` template references `{create_time}` /
    /// `{age_days}`; only then does `disk` pay one `statx` on `/`.
    pub disk_age_vars: bool,
    pub gpu_hide_integrated: bool,
    pub gpu_hide_discrete: bool,
}

pub fn collect_module_data_with_input_devices(
    id: &str,
    ctx: &CollectContext,
    // Kept for signature compatibility with main.rs; the parsed
    // /proc/bus/input/devices snapshot now lives in utils (OnceLock),
    // shared by keyboard/mouse/touchpad without dispatcher state.
    _input_devices: &mut Option<Option<String>>,
) -> Option<(String, HashMap<String, String>)> {
    collect_module_data(id, ctx)
}

pub fn collect_module_data(
    id: &str,
    ctx: &CollectContext,
) -> Option<(String, HashMap<String, String>)> {
    if let Some(val) = ctx.values_override.get(id) {
        let mut vars = HashMap::with_capacity(2);
        vars.insert("val".to_string(), val.clone());
        vars.insert("value".to_string(), val.clone());
        return Some((val.clone(), vars));
    }

    match id {
        // System
        "os" => system::os::collect(),
        "kernel" => system::kernel::collect(),
        "host" => system::host::collect(),
        "board" => system::board::collect(),
        "bios" => system::bios::collect(),
        "chassis" => system::chassis::collect(),
        "tpm" => system::tpm::collect(),
        "uptime" => system::uptime::collect(),
        "loadavg" => system::loadavg::collect(),
        "processes" => system::processes::collect(),
        "packages" => system::packages::collect(),
        "datetime" => system::datetime::collect(),
        "locale" => system::locale::collect(),
        "users" => system::users::collect(),
        "version" => system::version::collect(),
        "bootmgr" => system::bootmgr::collect(),
        "initsystem" => system::initsystem::collect(),
        "security" => system::security::collect(),

        // Visual
        "shell" => visual::shell::collect(),
        "terminal" => visual::terminal::collect(),
        "terminalfont" => visual::terminalfont::collect(),
        "terminalsize" => visual::terminalsize::collect(),
        "terminaltheme" => visual::terminaltheme::collect(),
        "editor" => visual::editor::collect(),
        "wm" => visual::wm::collect(),
        "wmtheme" => visual::wmtheme::collect(),
        "de" => visual::de::collect(),
        "theme" => visual::theme::collect(),
        "icons" => visual::icons::collect(),
        "font" => visual::font::collect(),
        "cursor" => visual::cursor::collect(),
        "wallpaper" => visual::wallpaper::collect(),

        // Hardware
        "cpu" => hardware::cpu::collect(),
        "cpucache" => hardware::cpucache::collect(),
        "cputemp" => hardware::cputemp::collect(),
        "cpuusage" => hardware::cpuusage::collect(),
        "gpu" => {
            hardware::gpu::collect_with_options(ctx.gpu_hide_integrated, ctx.gpu_hide_discrete)
        }
        "gpudriver" => hardware::gpudriver::collect(),
        "vulkan" => hardware::vulkan::collect(),
        "opengl" => hardware::opengl::collect(),
        "opencl" => hardware::opencl::collect(),
        "memory" => hardware::memory::collect(),
        "swap" => hardware::swap::collect(),
        "disk" => hardware::disk::collect_with_options(hardware::disk::DiskOptions {
            folders: ctx.disk_folders,
            show_removable: ctx.disk_show_removable,
            show_btrfs_subvolumes: ctx.disk_show_btrfs_subvolumes,
            age_vars: ctx.disk_age_vars,
        }),
        "physicaldisk" => hardware::physicaldisk::collect(),
        "physicalmemory" => hardware::physicalmemory::collect(),
        "diskio" => hardware::diskio::collect(),
        "brightness" => hardware::brightness::collect(),
        "battery" => hardware::battery::collect(),
        "poweradapter" => hardware::poweradapter::collect(),
        "powerprofile" => hardware::powerprofile::collect(),
        "display" => hardware::display::collect(),
        "displayserver" => hardware::displayserver::collect(),
        "resolution" => hardware::resolution::collect(),

        // Peripherals
        "keyboard" => peripherals::keyboard::collect(),
        "mouse" => peripherals::mouse::collect(),
        "touchpad" => peripherals::touchpad::collect(),
        "camera" => peripherals::camera::collect(),
        "gamepad" => peripherals::gamepad::collect(),
        "bluetooth" => peripherals::bluetooth::collect(),
        "bluetoothradio" => peripherals::bluetoothradio::collect(),
        "monitor" => peripherals::monitor::collect(),
        "audioserver" => peripherals::audioserver::collect(),
        "sound" => peripherals::sound::collect(),

        // Network
        "netadapter" => network::netadapter::collect(),
        "localip" => network::localip::collect(),
        "dns" => network::dns::collect(),
        "wifi" => network::wifi::collect(),
        "netio" => network::netio::collect(),
        "publicip" => {
            if ctx.is_network_enabled {
                network::publicip::collect_with_deadline(
                    ctx.publicip_host,
                    ctx.publicip_fallback,
                    ctx.network_deadline,
                )
            } else {
                None
            }
        }
        "weather" => {
            if ctx.is_network_enabled {
                network::weather::collect_with_deadline(
                    ctx.weather_ip,
                    ctx.weather_host,
                    ctx.weather_location,
                    ctx.weather_format,
                    ctx.weather_imperial,
                    ctx.network_deadline,
                )
            } else {
                None
            }
        }

        // System Detail & Content
        "btrfs" => detail::btrfs::collect(),
        "zpool" => detail::zpool::collect(),
        "codec" => detail::codec::collect(),
        "lm" => detail::lm::collect(),
        "containers" => detail::containers::collect(),
        "top" => detail::top::collect_with_budget(ctx.top_workers),
        "command" => detail::command::collect(),
        "custom" => detail::custom::collect(),

        "quote" => content::quote::collect_with_file(ctx.quotes_file),
        "git" => content::git::collect(),
        "devenv" => content::devenv::collect(),

        _ => None,
    }
}
