use std::{
    fmt, fs,
    path::{Path, PathBuf},
};

use crate::modules::ALL_MODULES;

use super::{Config, parse_content};

/// Result of `--check-config`: errors fail the check (exit 1), warnings are
/// printed to stderr but keep exit code 0.
pub struct CheckOutcome {
    pub message: Option<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    /// The config file that was actually checked (explicit
    /// `--config` or the discovered one); `None` means no file was
    /// found and built-in defaults apply. Printed by
    /// `--check-config` in every outcome, success or failure.
    pub config_path: Option<PathBuf>,
}

pub fn check_config(custom: Option<&Path>) -> CheckOutcome {
    let discovered = if custom.is_none() {
        Config::find_config_path(None)
    } else {
        None
    };
    let Some(path) = custom.or(discovered.as_deref()) else {
        return CheckOutcome {
            message: Some("Configuration is valid (built-in defaults)".into()),
            errors: Vec::new(),
            warnings: Vec::new(),
            config_path: None,
        };
    };

    let unreadable = |error: &dyn fmt::Display| CheckOutcome {
        message: None,
        errors: vec![format!(
            "{}: could not read config: {error}",
            path.display()
        )],
        warnings: Vec::new(),
        config_path: Some(path.to_path_buf()),
    };
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(err) => return unreadable(&err),
    };
    if !metadata.is_file() {
        return unreadable(&"not a regular file");
    }
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) => return unreadable(&err),
    };
    let mut checker = Checker::new(path.to_path_buf());
    parse_content(&content, None, Some(&mut checker));
    // Preset existence is validated here, not during the runtime
    // parse: the name may resolve to a user preset file, and probing
    // the presets directory on every run would tax the default path.
    if let Some((line, name)) = checker.preset_ref.take() {
        if !crate::presets::preset_exists(&name) {
            checker.error(
                line,
                format_args!(
                    "unknown preset `{name}` (no built-in and no user preset file; \
                     see --list-presets)"
                ),
            );
        } else if let Some(preset_path) = crate::presets::user_preset_file(&name) {
            // The referenced user preset file gets the same scrutiny
            // as the config itself.
            if let Ok(preset_content) = fs::read_to_string(&preset_path) {
                let preset_cfg = Config::parse_named(&preset_content, &preset_path);
                checker.errors.extend(preset_cfg.diagnostics);
            }
        }
    }
    CheckOutcome {
        message: checker
            .errors
            .is_empty()
            .then(|| "Configuration is valid".to_string()),
        errors: checker.errors,
        warnings: checker.warnings,
        config_path: Some(path.to_path_buf()),
    }
}

pub(super) struct Checker {
    path: PathBuf,
    /// Full validation for `--check-config`. At runtime only errors
    /// surface (as one warning), so warning formatting and the
    /// unknown-template-variable scan are skipped there: with many
    /// heavy `[format]` templates they cost more than rendering.
    pub(super) full: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    preset_line: Option<usize>,
    /// Last `preset = <name>` seen, with its line, for the deferred
    /// existence check in `check_config`.
    pub(super) preset_ref: Option<(usize, String)>,
    modules_line: Option<usize>,
    preset_modules_warned: bool,
}

impl Checker {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            path,
            full: true,
            errors: Vec::new(),
            warnings: Vec::new(),
            preset_line: None,
            preset_ref: None,
            modules_line: None,
            preset_modules_warned: false,
        }
    }

    fn locate(&self, line: usize, message: fmt::Arguments<'_>) -> String {
        if self.path.as_os_str().is_empty() {
            message.to_string()
        } else {
            format!("{}:{line}: {message}", self.path.display())
        }
    }

    pub(super) fn error(&mut self, line: usize, message: fmt::Arguments<'_>) {
        let text = self.locate(line, message);
        self.errors.push(text);
    }

    pub(super) fn warning(&mut self, line: usize, message: fmt::Arguments<'_>) {
        if !self.full {
            return;
        }
        let text = self.locate(line, message);
        self.warnings.push(format!("warning: {text}"));
    }

    pub(super) fn note_preset(&mut self, line: usize, name: &str) {
        self.preset_line = Some(line);
        self.preset_ref = Some((line, name.to_string()));
        self.warn_preset_and_modules(line);
    }

    pub(super) fn note_modules(&mut self, line: usize) {
        self.modules_line = Some(line);
        self.warn_preset_and_modules(line);
    }

    fn warn_preset_and_modules(&mut self, line: usize) {
        if self.preset_line.is_some() && self.modules_line.is_some() && !self.preset_modules_warned
        {
            self.preset_modules_warned = true;
            self.warning(
                line,
                format_args!(
                    "both `preset` and `modules` are set; the preset wins \
                     unless a CLI flag overrides it, so `modules` has no effect"
                ),
            );
        }
    }
}

pub(super) fn known_module(id: &str) -> bool {
    ALL_MODULES
        .iter()
        .any(|module| module.id.eq_ignore_ascii_case(id))
}

/// Validate one `[keys]`/`[format]`/`[values]`/top-level module setting.
/// `key` is already normalized to lowercase; `raw_key` is as written.
pub(super) fn check_module_setting(
    checker: &mut Checker,
    raw_key: &str,
    key: &str,
    section: &str,
    text: &str,
    line: usize,
) {
    if !known_module(key) {
        if section.is_empty() {
            checker.error(
                line,
                format_args!("unknown property or module ID `{raw_key}`"),
            );
        } else {
            checker.error(
                line,
                format_args!("unknown module ID `{raw_key}` in `[{section}]`"),
            );
        }
        return;
    }
    if raw_key != key {
        checker.warning(
            line,
            format_args!("module ID `{raw_key}` is normalized to `{key}`"),
        );
    }
    match section {
        "keys" if matches!(key, "title" | "separator" | "break") => {
            checker.warning(
                line,
                format_args!("[keys] `{key}` has no effect: layout modules have no key label"),
            );
        }
        "format" if matches!(key, "separator" | "break" | "colors") => {
            checker.warning(
                line,
                format_args!("[format] `{key}` has no effect: layout modules ignore templates"),
            );
        }
        "format" if key != "command" => {
            if let Err(error) = crate::template::validate(text) {
                checker.error(line, format_args!("invalid template for `{key}`: {error}"));
            } else if checker.full
                && let Some(known) = known_template_vars(key)
            {
                for var in crate::template::template_variables(text) {
                    // val/value come from a [values] override, which the
                    // checker cannot rule out for any module.
                    if matches!(var.as_str(), "val" | "value") || known.contains(&var.as_str()) {
                        continue;
                    }
                    if key == "cpucache"
                        && var.len() == 2
                        && var.starts_with('l')
                        && var[1..].bytes().all(|b| b.is_ascii_digit())
                    {
                        continue;
                    }
                    checker.warning(
                        line,
                        format_args!(
                            "template for `{key}` reads unknown variable `{{{var}}}`; \
                             it will print literally"
                        ),
                    );
                }
            }
        }
        "values" | "" if matches!(key, "title" | "separator" | "break" | "colors" | "command") => {
            checker.warning(
                line,
                format_args!(
                    "value override for `{key}` has no effect{}",
                    if key == "command" {
                        ": set the command under [format]"
                    } else {
                        ": layout modules ignore values"
                    }
                ),
            );
        }
        _ => {}
    }
}

/// Template variables each collector is known to supply, read off the
/// collector sources. `None` means "not covered": no warning is emitted
/// (dynamic variable sets like `devenv` tool names or `zpool` pool states).
/// Optional variables are included so legitimate templates stay quiet.
fn known_template_vars(module: &str) -> Option<&'static [&'static str]> {
    Some(match module {
        "title" => &[
            "user",
            "username",
            "short",
            "host",
            "hostname",
            "fqdn",
            "short_host",
            "full_user_name",
            "user_id",
        ],
        "custom" => &[],
        // System
        "os" => &[
            "name",
            "n",
            "version",
            "v",
            "arch",
            "a",
            "id",
            "version_id",
            "codename",
            "id_like",
            "variant",
            "build_id",
            "val",
            "value",
        ],
        "kernel" => &["release"],
        "bootmgr" => &["mode", "secure_boot", "name"],
        "initsystem" | "security" => &[],
        "host" => &["name", "version", "vendor", "family", "sku", "serial"],
        "board" => &["name", "vendor", "version", "serial"],
        "bios" => &["vendor", "version", "date", "type", "release"],
        "tpm" => &["version"],
        "chassis" => &["type", "vendor", "version", "serial"],
        "uptime" => &[
            "uptime",
            "days",
            "d",
            "hours",
            "h",
            "minutes",
            "mins",
            "m",
            "seconds",
            "secs",
            "s",
            "total_secs",
            "boot_time",
        ],
        "loadavg" => &["1m", "5m", "15m"],
        "processes" => &["count", "threads"],
        "packages" => &["count"],
        "datetime" => &["datetime"],
        "locale" => &["locale"],
        "users" => &["user"],
        "version" => &["version"],
        // Visual
        "shell" | "terminal" | "terminalsize" | "editor" | "wmtheme" | "de" => &[],
        "wm" => &["name", "n", "session"],
        "theme" | "icons" | "font" => &["name", "n", "qt", "gtk"],
        "terminalfont" => &["name", "n", "font"],
        "terminaltheme" => &["theme", "t"],
        "cursor" => &["name", "n", "size", "s"],
        "wallpaper" => &["wallpaper", "path", "source"],
        // Hardware
        "cpu" => &[
            "name",
            "n",
            "cores",
            "c",
            "lcores",
            "f",
            "freq",
            "mhz",
            "gflops",
            "pcores",
            "layout",
            "microarch",
            "uarch",
            "simd",
        ],
        "cpucache" => &["l1", "l2", "l3"],
        "cputemp" => &[
            "temp",
            "t",
            "celsius",
            "c",
            "fahrenheit",
            "f",
            "color",
            "reset",
        ],
        "cpuusage" => &["pct", "p", "usage"],
        "powerprofile" => &["profile", "p"],
        "poweradapter" => &[
            "online",
            "type",
            "wattage",
            "manufacturer",
            "model",
            "serial",
        ],
        "gpu" => &["name", "type", "driver"],
        "gpudriver" => &["driver"],
        "vulkan" => &["drivers", "count", "api_version"],
        "opengl" | "opencl" => &["drivers", "count"],
        "memory" => &[
            "used",
            "u",
            "total",
            "t",
            "free",
            "f",
            "available",
            "a",
            "pct",
            "p",
        ],
        "swap" => &["used", "total", "pct"],
        "disk" => &[
            "mount",
            "m",
            "used",
            "u",
            "total",
            "t",
            "pct",
            "p",
            "create_time",
            "age_days",
        ],
        "physicaldisk" => &["disks"],
        "physicalmemory" => &["total", "t", "bytes", "slots", "speed", "type"],
        "diskio" => &["read", "write", "total", "read_bytes", "write_bytes"],
        "brightness" => &["pct"],
        "battery" => &[
            "pct",
            "p",
            "status",
            "s",
            "raw_status",
            "charging",
            "discharging",
            "cycle_count",
            "temp",
            "energy_now",
            "energy_full",
            "wh",
            "watthours",
            "time_remaining",
            "time_remaining_secs",
            "health_pct",
        ],
        "display" => &["display"],
        "displayserver" => &["server", "s"],
        "resolution" => &["res"],
        // Peripherals
        "keyboard" => &["keyboard", "serial"],
        "mouse" => &["mouse", "serial"],
        "touchpad" => &["touchpad"],
        "camera" => &["camera"],
        "gamepad" => &["gamepad", "serial", "battery"],
        "bluetooth" => &["bluetooth"],
        "bluetoothradio" => &["bluetoothradio"],
        "monitor" | "audioserver" => &[],
        "sound" => &["sound"],
        // Network
        "netadapter" => &["adapters"],
        "localip" => &["ip", "ifname"],
        "dns" => &["dns"],
        "wifi" => &["interface", "quality", "signal", "dbm"],
        "netio" => &["rx", "tx", "total"],
        "publicip" => &["ip"],
        "weather" => &["weather"],
        // Detail / content
        "btrfs" => &[
            "used",
            "total",
            "free",
            "pct",
            "mount",
            "label",
            "nodesize",
            "sectorsize",
        ],
        "codec" => &["codec", "c", "card"],
        "lm" => &["max", "maxc", "sensors", "fans"],
        "containers" => &["container", "name"],
        "top" => &["name", "pid", "rss", "rss_bytes", "top", "count"],
        "quote" => &["quote", "q", "author", "a"],
        "git" => &[],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diagnostics(content: &str) -> (Vec<String>, Vec<String>) {
        let mut checker = Checker::new(PathBuf::from("fixture.toml"));
        parse_content(content, None, Some(&mut checker));
        (checker.errors, checker.warnings)
    }

    #[test]
    fn accepts_documented_config_syntax() {
        let fixture = r##"logo = auto
theme = "Adwaita#Dark" # override, not a palette
os = "Bubuntu x228_1337"
modules = [ title, "memory",
    # The list can contain bare or quoted IDs.
    'break', command, custom,
]
[bar] # sizing
width = 20
empty = ""
[style]
theme = dracula
key_color = "#89b4fa" # hex color
title_color = bright_cyan
bold_key = false
[keys]
memory = "RAM #1"
colors = "Palette"
[values]
host = "WRX90 Workstation"
[format]
memory = "{used + 2..4 GiB} / {total} {bar} {pct}%"
uptime = "{days}d {hours}h {minutes}m {seconds}s since {boot_time}"
battery = "{pct}% {time_remaining} ({time_remaining_secs}s) health {health_pct}% cycles {cycle_count}"
command = "printf '# %s' '{not a template'"
[border]
enabled = true
title_align = center
[network]
weather_ip = ""
weather_location = "Kyiv"
weather_format = "%l: %c %t"
weather_unit = imperial
"##;
        let (errors, warnings) = diagnostics(fixture);
        assert!(errors.is_empty(), "{errors:?}");
        // The quoted-theme hint is the only warning this fixture earns.
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("[values]"), "{warnings:?}");
        let cfg = Config::parse(fixture);
        assert_eq!(
            cfg.modules,
            ["title", "memory", "break", "command", "custom"]
        );
        assert_eq!(cfg.bar_width, 20);
        assert_eq!(cfg.key_color.as_deref(), Some("#89b4fa"));
        assert_eq!(cfg.title_color.as_deref(), Some("bright_cyan"));
        assert_eq!(cfg.values["theme"], "Adwaita#Dark");
        assert_eq!(cfg.keys["memory"], "RAM #1");
        assert_eq!(cfg.keys["colors"], "Palette");
        assert_eq!(cfg.weather_location, "Kyiv");
        assert_eq!(cfg.weather_format, "%l: %c %t");
        assert!(cfg.weather_imperial);
        assert_eq!(cfg.format["command"], "printf '# %s' '{not a template'");
        assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);
    }

    #[test]
    fn weather_keys_default_validate_and_overlay() {
        // Defaults: locate by IP, wttr.in format 1, metric.
        let cfg = Config::parse("");
        assert_eq!(cfg.weather_location, "");
        assert_eq!(cfg.weather_format, "1");
        assert!(!cfg.weather_imperial);
        assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);

        // Case-insensitive unit; quoted location/format stay literal.
        let cfg =
            Config::parse("[network]\nweather_location = \"New York\"\nweather_unit = Imperial\n");
        assert_eq!(cfg.weather_location, "New York");
        assert!(cfg.weather_imperial);
        assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);

        // An unknown unit is a check-config error and keeps metric.
        let (errors, _) = diagnostics("[network]\nweather_unit = kelvin\n");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("metric or imperial"), "{errors:?}");
        let cfg = Config::parse("[network]\nweather_unit = kelvin\n");
        assert!(!cfg.weather_imperial);
        assert_eq!(cfg.diagnostics.len(), 1, "{:?}", cfg.diagnostics);

        // A user preset overlays only the weather keys it sets.
        let mut cfg = Config::parse(
            "[network]\nweather_location = \"Kyiv\"\nweather_format = \"3\"\nweather_unit = imperial\n",
        );
        let preset = Config::parse("[network]\nweather_location = \"Lviv\"\n");
        cfg.overlay_preset(preset);
        assert_eq!(cfg.weather_location, "Lviv");
        assert_eq!(cfg.weather_format, "3");
        assert!(cfg.weather_imperial);
    }

    #[test]
    fn reports_schema_errors_at_the_source_lines() {
        let fixture = "fast = yes\npreset = imaginary\ntheme = invalid\nfats = true\n[bar]\nwidth = -1\nwidht = 10\n[style]\nbold_key = \"true\"\ntheme = invalid\nkey_color = \"not-a-color\"\n[keys]\ntypo = label\n[values]\ntypo = value\n[format]\ntypo = value\nmemory = \"{used\"\n[other]\n";
        let (errors, _) = diagnostics(fixture);
        for (line, detail) in [
            (1, "boolean"),
            (3, "theme"),
            (4, "fats"),
            (6, "integer"),
            (7, "widht"),
            (9, "boolean"),
            (10, "theme"),
            (11, "key_color"),
            (13, "typo"),
            (15, "typo"),
            (17, "typo"),
            (18, "memory"),
            (19, "other"),
        ] {
            assert!(
                errors
                    .iter()
                    .any(|err| err.starts_with(&format!("fixture.toml:{line}:"))
                        && err.contains(detail)),
                "missing {detail} diagnostic for line {line}: {errors:?}"
            );
        }
    }

    #[test]
    fn diagnoses_broken_multiline_lists_and_recovers() {
        let fixture = "modules = [os\n    unknown,\n    disk,,\n[bar]\nwidth = nope\n";
        let (errors, _) = diagnostics(fixture);
        for (line, detail) in [
            (1, "unterminated"),
            (2, "comma"),
            (2, "unknown"),
            (3, "empty"),
            (5, "integer"),
        ] {
            assert!(
                errors
                    .iter()
                    .any(|err| err.starts_with(&format!("fixture.toml:{line}:"))
                        && err.contains(detail)),
                "missing {detail} diagnostic for line {line}: {errors:?}"
            );
        }
    }

    #[test]
    fn diagnoses_malformed_lines() {
        let (errors, _) = diagnostics(
            "not an assignment\n= missing-key\nlogo =\n[bar\nlogo = \"unfinished\n[bar] trailing\nlogo == none\n",
        );
        assert_eq!(errors.len(), 7, "{errors:?}");
        for (index, error) in errors.iter().enumerate() {
            assert!(
                error.starts_with(&format!("fixture.toml:{}:", index + 1)),
                "{error}"
            );
        }
    }

    #[test]
    fn warns_about_preset_and_modules_case_and_layout_keys() {
        let fixture = "preset = minimal\nmodules = [OS, Memory]\n[keys]\ntitle = \"Nope\"\nMEMORY = \"RAM\"\n[format]\nmemory = \"{usedd} / {total}\"\n";
        let (errors, warnings) = diagnostics(fixture);
        assert!(errors.is_empty(), "{errors:?}");
        for detail in [
            "both `preset` and `modules`",
            "`OS` is normalized to `os`",
            "`Memory` is normalized to `memory`",
            "[keys] `title` has no effect",
            "`MEMORY` is normalized to `memory`",
            "unknown variable `{usedd}`",
        ] {
            assert!(
                warnings.iter().any(|w| w.contains(detail)),
                "missing warning {detail}: {warnings:?}"
            );
        }
        let cfg = Config::parse(fixture);
        assert_eq!(cfg.modules, ["os", "memory"]);
        assert_eq!(cfg.keys["memory"], "RAM");
    }

    #[test]
    fn escapes_in_double_quotes_expand_single_quotes_stay_literal() {
        let fixture = "[keys]\ncustom = \"Say \\\"hi\\\"\\tthere\"\n[format]\ncustom = \"line1\\nline2 \\\\ done\"\ncommand = \"printf 'a\\tb\\n'\"\n[values]\nos = 'literal \\n stays'\n";
        let (errors, _) = diagnostics(fixture);
        assert!(errors.is_empty(), "{errors:?}");
        let cfg = Config::parse(fixture);
        assert_eq!(cfg.keys["custom"], "Say \"hi\"\tthere");
        assert_eq!(cfg.format["custom"], "line1\nline2 \\ done");
        assert_eq!(cfg.format["command"], "printf 'a\tb\n'");
        assert_eq!(cfg.values["os"], "literal \\n stays");
        let (errors, _) = diagnostics("[values]\nos = \"bad \\q escape\"\n");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("invalid escape"), "{errors:?}");
    }

    #[test]
    fn runtime_parse_collects_diagnostics() {
        // `preset = imaginary` is not a parse diagnostic: existence
        // (built-in or user file) is checked by --check-config and at
        // selection time, never by probing the filesystem here.
        let cfg = Config::parse("fast = yes\npreset = imaginary\n[style]\nkey_color = nope\n");
        assert_eq!(cfg.diagnostics.len(), 2, "{:?}", cfg.diagnostics);
        assert!(!cfg.fast);
    }

    #[test]
    fn image_keys_parse_and_validate() {
        use crate::ui::image::ProtocolChoice;
        let cfg = Config::parse(
            "image = \"~/logo.png\"\nimage_cols = 40\nimage_rows = 20\nimage_protocol = kitty\n",
        );
        assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);
        assert_eq!(cfg.image.as_deref(), Some("~/logo.png"));
        assert_eq!(cfg.image_cols, Some(40));
        assert_eq!(cfg.image_rows, Some(20));
        assert_eq!(cfg.image_protocol, ProtocolChoice::Kitty);

        let cfg = Config::parse("image_cols = 0\nimage_rows = nope\nimage_protocol = sixel\n");
        assert_eq!(cfg.image_cols, None);
        assert_eq!(cfg.image_rows, None);
        assert_eq!(cfg.image_protocol, ProtocolChoice::Auto);
        assert_eq!(cfg.diagnostics.len(), 3, "{:?}", cfg.diagnostics);
        assert!(
            cfg.diagnostics.iter().any(|d| d.contains("sixel")),
            "{:?}",
            cfg.diagnostics
        );
    }

    #[test]
    fn privacy_style_and_bar_keys_parse_and_validate() {
        let cfg = Config::parse(
            "privacy = true\n[style]\nseparator = \" -> \"\nkey_width = 12\nkey_padding_left = 2\n[bar]\nyellow_at = 70\nred_at = 90\nmono = true\n",
        );
        assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);
        assert!(cfg.privacy);
        assert_eq!(cfg.separator, " -> ");
        assert_eq!(cfg.key_width, 12);
        assert_eq!(cfg.key_padding_left, 2);
        assert_eq!(
            (cfg.bar_yellow_at, cfg.bar_red_at, cfg.bar_mono),
            (70, 90, true)
        );
        let cfg = Config::parse("[style]\nseparator_color = bright_red\n");
        assert_eq!(cfg.separator_color.as_deref(), Some("bright_red"));
        assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);
        assert_eq!(Config::parse("").separator_color, None);

        // Defaults reproduce the historical output.
        let cfg = Config::parse("");
        assert!(!cfg.privacy);
        assert_eq!(cfg.separator, ": ");
        assert_eq!((cfg.key_width, cfg.key_padding_left), (0, 0));
        assert_eq!(
            (cfg.bar_yellow_at, cfg.bar_red_at, cfg.bar_mono),
            (60, 85, false)
        );

        // Invalid values are errors and fall back to defaults.
        for (fixture, detail) in [
            ("privacy = yes\n", "boolean"),
            ("[style]\nkey_width = 65\n", "0..=64"),
            ("[style]\nkey_width = -1\n", "0..=64"),
            ("[style]\nkey_padding_left = \"2\"\n", "0..=64"),
            ("[bar]\nyellow_at = 101\n", "0..=100"),
            ("[bar]\nred_at = -5\n", "0..=100"),
            ("[bar]\nmono = yes\n", "boolean"),
            ("[style]\nseparater = \"x\"\n", "separater"),
            (
                "[style]\nseparator_color = \"not-a-color\"\n",
                "separator_color",
            ),
        ] {
            let (errors, _) = diagnostics(fixture);
            assert!(
                errors.iter().any(|e| e.contains(detail)),
                "{fixture:?}: {errors:?}"
            );
            let cfg = Config::parse(fixture);
            assert!(!cfg.diagnostics.is_empty(), "{fixture:?}");
            assert_eq!((cfg.key_width, cfg.key_padding_left), (0, 0), "{fixture:?}");
        }

        // yellow_at must be below red_at, against defaults too.
        for fixture in [
            "[bar]\nyellow_at = 85\nred_at = 85\n",
            "[bar]\nred_at = 50\nyellow_at = 60\n",
            "[bar]\nyellow_at = 90\n",
            "[bar]\nred_at = 60\n",
        ] {
            let (errors, _) = diagnostics(fixture);
            assert!(
                errors
                    .iter()
                    .any(|e| e.contains("yellow_at") && e.contains("red_at")),
                "{fixture:?}: {errors:?}"
            );
            let cfg = Config::parse(fixture);
            assert_eq!((cfg.bar_yellow_at, cfg.bar_red_at), (60, 85), "{fixture:?}");
        }
        // A user preset overlays only the keys it explicitly sets.
        let mut cfg = Config::parse("[style]\nseparator = \" | \"\n");
        cfg.overlay_preset(Config::parse("privacy = true\n[bar]\nmono = true\n"));
        assert!(cfg.privacy && cfg.bar_mono);
        assert_eq!(cfg.separator, " | ", "omitted preset keys inherit");

        // Boundary values are fine.
        let cfg = Config::parse("[bar]\nyellow_at = 0\nred_at = 100\n");
        assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);
        assert_eq!((cfg.bar_yellow_at, cfg.bar_red_at), (0, 100));
    }

    #[test]
    fn check_config_reports_the_loaded_path() {
        // Explicit file: path is reported on success and on error.
        let dir = std::env::temp_dir().join(format!("omnifetch-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("good.toml");
        std::fs::write(&good, "privacy = true\n").unwrap();
        let outcome = check_config(Some(&good));
        assert_eq!(outcome.config_path.as_deref(), Some(good.as_path()));
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        assert_eq!(outcome.message.as_deref(), Some("Configuration is valid"));

        let bad = dir.join("bad.toml");
        std::fs::write(&bad, "[bar]\nyellow_at = 90\n").unwrap();
        let outcome = check_config(Some(&bad));
        assert_eq!(outcome.config_path.as_deref(), Some(bad.as_path()));
        assert!(!outcome.errors.is_empty());
        assert!(outcome.message.is_none());

        let missing = dir.join("missing.toml");
        let outcome = check_config(Some(&missing));
        assert_eq!(outcome.config_path.as_deref(), Some(missing.as_path()));
        assert_eq!(outcome.errors.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn conditional_template_variables_are_checked() {
        // Known condition variable: quiet. Unknown: the same warning
        // an ordinary `{var}` read earns.
        let (errors, warnings) = diagnostics("[format]\ngpu = \"{name}{?driver} ({driver}){?}\"\n");
        assert!(errors.is_empty(), "{errors:?}");
        assert!(warnings.is_empty(), "{warnings:?}");
        let (errors, warnings) = diagnostics("[format]\ngpu = \"{name}{?dirver} ({dirver}){?}\"\n");
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0].contains("unknown variable `{dirver}`"),
            "{warnings:?}"
        );
        // Unbalanced markers are template errors with a line number.
        let (errors, _) = diagnostics("[format]\ngpu = \"{?driver} ({driver})\"\n");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("unclosed conditional block"),
            "{errors:?}"
        );
    }

    #[test]
    fn slice_e_keys_are_known_properties() {
        let fixture = "logo_padding_left = 2\nlogo_padding_right = 5\nlogo_padding_top = 1\nlogo_padding_bottom = 0\n[style]\nkey_language = auto\ndisable_linewrap = true\n";
        let (errors, warnings) = diagnostics(fixture);
        assert!(errors.is_empty(), "{errors:?}");
        assert!(warnings.is_empty(), "{warnings:?}");
        // Misplaced or invalid values are diagnosed, not swallowed.
        let (errors, _) = diagnostics("[style]\nlogo_padding_left = 2\n");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("unknown property `logo_padding_left`"),
            "{errors:?}"
        );
        let (errors, _) = diagnostics("key_language = ru\n");
        assert_eq!(errors.len(), 1, "{errors:?}");
    }

    #[test]
    fn explicit_unreadable_paths_do_not_fall_back() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"));
        let missing = workspace.join("Cargo.toml").join("config.toml");
        for path in [workspace, missing.as_path()] {
            let outcome = check_config(Some(path));
            assert_eq!(outcome.errors.len(), 1);
            assert!(outcome.message.is_none());
            assert!(outcome.errors[0].starts_with(format!("{}:", path.display()).as_str()));
            // The runtime loader agrees: explicit paths are hard errors.
            assert!(Config::load(Some(path)).is_err());
        }
    }
}
