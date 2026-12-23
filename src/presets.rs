//! Preset definitions according to PRESETS.md, plus user preset
//! files from the XDG config directory (see the bottom half).

pub struct Preset {
    pub name: &'static str,
    pub description: &'static str,
    pub modules: &'static [&'static str],
}

impl Preset {
    pub fn module_count(&self) -> usize {
        self.modules
            .iter()
            .filter(|&&id| !matches!(id, "title" | "separator" | "break"))
            .count()
    }
}

pub const PRESETS: &[Preset] = &[
    Preset {
        name: "minimal",
        description: "Just OS, kernel, uptime, memory",
        modules: &["title", "separator", "os", "kernel", "uptime", "memory"],
    },
    Preset {
        name: "pfetch",
        description: "Same as pfetch",
        modules: &[
            "title", "os", "host", "kernel", "uptime", "packages", "memory",
        ],
    },
    Preset {
        name: "nitch",
        description: "Same as nitch",
        modules: &[
            "title", "os", "host", "kernel", "uptime", "packages", "shell", "memory",
        ],
    },
    Preset {
        name: "paleofetch",
        description: "Same as paleofetch",
        modules: &[
            "title",
            "separator",
            "os",
            "host",
            "kernel",
            "uptime",
            "packages",
            "shell",
            "terminal",
            "cpu",
            "gpu",
            "memory",
        ],
    },
    Preset {
        name: "compact",
        description: "Dense, no blank lines",
        modules: &[
            "title",
            "separator",
            "os",
            "host",
            "kernel",
            "uptime",
            "packages",
            "shell",
            "wm",
            "terminal",
            "cpu",
            "gpu",
            "memory",
            "disk",
            "colors",
        ],
    },
    Preset {
        name: "hardware",
        description: "Hardware audit",
        modules: &[
            "host",
            "board",
            "bios",
            "chassis",
            "cpu",
            "cpucache",
            "cputemp",
            "gpu",
            "memory",
            "physicalmemory",
            "swap",
            "disk",
            "physicaldisk",
            "battery",
            "display",
        ],
    },
    Preset {
        name: "catnap",
        description: "Same as catnap",
        modules: &[
            "title",
            "separator",
            "os",
            "kernel",
            "uptime",
            "packages",
            "shell",
            "terminal",
            "wm",
            "de",
            "theme",
            "icons",
            "cpu",
            "gpu",
            "memory",
        ],
    },
    Preset {
        name: "macchina",
        description: "Same as macchina",
        modules: &[
            "host", "os", "kernel", "uptime", "packages", "shell", "terminal", "wm", "de", "cpu",
            "cputemp", "gpu", "memory", "swap", "disk", "battery",
        ],
    },
    Preset {
        name: "sysprint",
        description: "Same as sysprint, sectioned",
        modules: &[
            "title",
            "separator",
            "os",
            "kernel",
            "uptime",
            "initsystem",
            "break",
            "wm",
            "de",
            "shell",
            "terminal",
            "editor",
            "break",
            "cpu",
            "gpu",
            "memory",
            "disk",
            "battery",
            "colors",
        ],
    },
    Preset {
        name: "neofetch",
        description: "Same as Neofetch 7.x",
        modules: &[
            "title",
            "separator",
            "os",
            "host",
            "kernel",
            "uptime",
            "packages",
            "shell",
            "resolution",
            "de",
            "wm",
            "wmtheme",
            "theme",
            "icons",
            "terminal",
            "cpu",
            "gpu",
            "memory",
            "break",
            "colors",
        ],
    },
    Preset {
        name: "modern",
        description: "Temperatures, load, network",
        modules: &[
            "title",
            "separator",
            "os",
            "host",
            "kernel",
            "uptime",
            "loadavg",
            "processes",
            "packages",
            "shell",
            "terminal",
            "wm",
            "cpu",
            "cputemp",
            "cpuusage",
            "gpu",
            "memory",
            "disk",
            "localip",
            "battery",
            "colors",
        ],
    },
    Preset {
        name: "fastfetch",
        description: "Same as fastfetch",
        modules: &[
            "title",
            "separator",
            "os",
            "host",
            "kernel",
            "uptime",
            "packages",
            "shell",
            "display",
            "de",
            "wm",
            "wmtheme",
            "theme",
            "icons",
            "font",
            "cursor",
            "terminal",
            "terminalfont",
            "cpu",
            "gpu",
            "memory",
            "swap",
            "disk",
            "localip",
            "battery",
            "poweradapter",
            "locale",
            "break",
            "colors",
        ],
    },
    Preset {
        name: "detailed",
        description: "Maximum information, no monitoring",
        modules: &[
            "title",
            "separator",
            "os",
            "kernel",
            "bootmgr",
            "initsystem",
            "security",
            "host",
            "board",
            "bios",
            "chassis",
            "uptime",
            "processes",
            "packages",
            "locale",
            "break",
            "shell",
            "terminal",
            "terminalfont",
            "editor",
            "wm",
            "de",
            "theme",
            "icons",
            "font",
            "cursor",
            "break",
            "cpu",
            "cpucache",
            "gpu",
            "gpudriver",
            "memory",
            "swap",
            "disk",
            "physicaldisk",
            "display",
            "resolution",
            "battery",
            "audioserver",
            "localip",
            "dns",
            "break",
            "colors",
        ],
    },
    Preset {
        name: "all",
        description: "Every local module (--network adds the two others)",
        modules: &[
            "title",
            "separator",
            "os",
            "kernel",
            "bootmgr",
            "initsystem",
            "security",
            "host",
            "board",
            "bios",
            "tpm",
            "chassis",
            "uptime",
            "loadavg",
            "processes",
            "packages",
            "datetime",
            "locale",
            "users",
            "version",
            "break",
            "shell",
            "terminal",
            "terminalfont",
            "terminalsize",
            "terminaltheme",
            "editor",
            "wm",
            "wmtheme",
            "de",
            "theme",
            "icons",
            "font",
            "cursor",
            "wallpaper",
            "break",
            "cpu",
            "cpucache",
            "cputemp",
            "cpuusage",
            "powerprofile",
            "poweradapter",
            "gpu",
            "gpudriver",
            "vulkan",
            "opengl",
            "opencl",
            "memory",
            "swap",
            "disk",
            "physicaldisk",
            "physicalmemory",
            "diskio",
            "brightness",
            "battery",
            "display",
            "displayserver",
            "resolution",
            "break",
            "keyboard",
            "mouse",
            "touchpad",
            "camera",
            "gamepad",
            "bluetooth",
            "bluetoothradio",
            "monitor",
            "audioserver",
            "sound",
            "break",
            "netadapter",
            "localip",
            "dns",
            "wifi",
            "netio",
            "break",
            "btrfs",
            "zpool",
            "codec",
            "lm",
            "containers",
            "top",
            "break",
            "quote",
            "git",
            "devenv",
            "custom",
            "command",
            "break",
            "colors",
        ],
    },
];

pub fn find_preset(name: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.name.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fastfetch_preset_matches_fastfetch_default() {
        // fastfetch 2.72.0 --gen-config default structure.
        let preset = find_preset("fastfetch").unwrap();
        assert_eq!(
            preset.modules,
            &[
                "title",
                "separator",
                "os",
                "host",
                "kernel",
                "uptime",
                "packages",
                "shell",
                "display",
                "de",
                "wm",
                "wmtheme",
                "theme",
                "icons",
                "font",
                "cursor",
                "terminal",
                "terminalfont",
                "cpu",
                "gpu",
                "memory",
                "swap",
                "disk",
                "localip",
                "battery",
                "poweradapter",
                "locale",
                "break",
                "colors",
            ]
        );
        assert_eq!(preset.module_count(), 26);
    }
}

// --- User preset files ----------------------------------------------------
//
// A user preset is a file `<name>.toml` in
// `$XDG_CONFIG_HOME/omnifetch/presets/` or
// `~/.config/omnifetch/presets/`, written in the same TOML subset as
// the main config (see CONFIG.md / PRESETS.md). It shadows a built-in
// preset of the same name: the file is the user's explicit override,
// and `--all` / `--fast` remain the escape hatch to the built-ins.
// Only an explicit preset request (`-p`, `preset =` in the config,
// `--list-presets`) ever looks at these directories; the default run
// does not touch them.

use std::path::{Path, PathBuf};

use crate::config::{Config, explicit};

/// Directories searched for user preset files, in priority order:
/// `$XDG_CONFIG_HOME/omnifetch/presets`, then
/// `~/.config/omnifetch/presets` (deduplicated).
pub fn user_preset_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::with_capacity(2);
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        dirs.push(PathBuf::from(xdg).join("omnifetch/presets"));
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        let dir = PathBuf::from(home).join(".config/omnifetch/presets");
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// A preset name is a bare file stem: letters, digits, `-`, `_`, `.`
/// (not leading), optionally written with the `.toml` suffix. Path
/// separators and `..` are rejected so `-p` can never escape the
/// presets directory.
fn normalize_preset_name(name: &str) -> Option<&str> {
    let stem = name
        .strip_suffix(".toml")
        .or_else(|| name.strip_suffix(".TOML"))
        .unwrap_or(name);
    if stem.is_empty()
        || stem.starts_with('.')
        || stem.contains("..")
        || !stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return None;
    }
    Some(stem)
}

/// Find the user preset file for `name` in `dirs` (exact file name
/// first, then a case-insensitive stem match, mirroring built-in
/// name lookup). Files in `exclude` (already applied in a nested
/// `preset =` chain) are skipped, so `modern.toml` containing
/// `preset = modern` bases itself on the built-in `modern`.
fn find_user_preset_file(name: &str, dirs: &[PathBuf], exclude: &[PathBuf]) -> Option<PathBuf> {
    let excluded = |path: &Path| {
        let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        exclude.contains(&canon)
    };
    for dir in dirs {
        let exact = dir.join(format!("{name}.toml"));
        if exact.symlink_metadata().is_ok() && !excluded(&exact) {
            return Some(exact);
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let is_toml = path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"));
            if is_toml && stem.eq_ignore_ascii_case(name) && !excluded(&path) {
                return Some(path);
            }
        }
    }
    None
}

/// The user preset file for `name`, if one exists.
pub fn user_preset_file(name: &str) -> Option<PathBuf> {
    let stem = normalize_preset_name(name)?;
    find_user_preset_file(stem, &user_preset_dirs(), &[])
}

/// Does a preset name resolve at all (user file or built-in)?
/// Used by `--check-config`; probes the presets directories.
pub fn preset_exists(name: &str) -> bool {
    match normalize_preset_name(name) {
        Some(stem) => {
            find_user_preset_file(stem, &user_preset_dirs(), &[]).is_some()
                || find_preset(stem).is_some()
        }
        None => false,
    }
}

/// Result of applying a preset to a config.
pub struct AppliedPreset {
    /// Module list the preset selects, or `None` for a settings-only
    /// user preset (the caller's module selection stands).
    pub modules: Option<Vec<String>>,
    /// User preset files applied, outermost last; the caller folds
    /// them into the cache fingerprint.
    pub files: Vec<PathBuf>,
}

pub enum PresetError {
    /// No user file and no built-in with this name.
    NotFound(String),
    /// A user preset file exists but cannot be used; the message is
    /// ready to print (path and line where known).
    Invalid(String),
}

/// Resolve `name` (user file first, then built-in) and apply it to
/// `cfg`: a user file overlays its explicitly-set settings onto the
/// config (see [`Config::overlay_preset`]); a built-in only selects
/// modules. A user file may itself contain `preset = <base>` without
/// `modules`, in which case the base is applied first and the file's
/// settings tweak it.
pub fn apply_preset(cfg: &mut Config, name: &str) -> Result<AppliedPreset, PresetError> {
    apply_preset_in(cfg, name, &user_preset_dirs(), &mut Vec::new())
}

fn apply_preset_in(
    cfg: &mut Config,
    name: &str,
    dirs: &[PathBuf],
    seen: &mut Vec<PathBuf>,
) -> Result<AppliedPreset, PresetError> {
    let Some(stem) = normalize_preset_name(name) else {
        return Err(PresetError::Invalid(format!(
            "omnifetch: invalid preset name `{name}` \
             (expected a bare name like `modern`, no path separators)"
        )));
    };
    if let Some(path) = find_user_preset_file(stem, dirs, seen) {
        let content = std::fs::read_to_string(&path).map_err(|err| {
            PresetError::Invalid(format!(
                "omnifetch: could not read preset file {}: {err}",
                path.display()
            ))
        })?;
        let preset_cfg = Config::parse_named(&content, &path);
        if !preset_cfg.diagnostics.is_empty() {
            let mut message = format!("omnifetch: invalid preset file {}:", path.display());
            for diagnostic in &preset_cfg.diagnostics {
                message.push_str("\n  ");
                message.push_str(diagnostic);
            }
            return Err(PresetError::Invalid(message));
        }
        if preset_cfg.explicit == 0
            && preset_cfg.keys.is_empty()
            && preset_cfg.format.is_empty()
            && preset_cfg.values.is_empty()
        {
            return Err(PresetError::Invalid(format!(
                "omnifetch: preset file {} sets nothing \
                 (expected at least `modules = [...]` or another setting)",
                path.display()
            )));
        }
        // Nested base preset: only when this file does not select
        // modules itself (`modules` wins over `preset`, as in the
        // main config).
        let mut files = Vec::new();
        let mut modules = None;
        if preset_cfg.explicit & explicit::MODULES == 0
            && let Some(base) = preset_cfg.preset.as_deref()
        {
            if seen.len() >= 8 {
                return Err(PresetError::Invalid(format!(
                    "omnifetch: preset {}: `preset = {base}` chain is too deep \
                         (cycle?)",
                    path.display()
                )));
            }
            seen.push(std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone()));
            let applied = apply_preset_in(cfg, base, dirs, seen);
            seen.pop();
            let applied = applied.map_err(|err| match err {
                PresetError::NotFound(base) => PresetError::Invalid(format!(
                    "omnifetch: preset {}: unknown base preset `{base}`",
                    path.display()
                )),
                invalid => invalid,
            })?;
            modules = applied.modules;
            files = applied.files;
        }
        let own_modules = preset_cfg.explicit & explicit::MODULES != 0;
        let own_fast = preset_cfg.explicit & explicit::FAST != 0 && preset_cfg.fast;
        cfg.overlay_preset(preset_cfg);
        if own_modules {
            modules = Some(cfg.modules.clone());
        } else if modules.is_none() && own_fast {
            modules = Some(
                find_preset("minimal")
                    .expect("built-in minimal")
                    .modules
                    .iter()
                    .map(|&id| id.to_string())
                    .collect(),
            );
        }
        files.push(path);
        return Ok(AppliedPreset { modules, files });
    }
    if let Some(preset) = find_preset(stem) {
        return Ok(AppliedPreset {
            modules: Some(preset.modules.iter().map(|&id| id.to_string()).collect()),
            files: Vec::new(),
        });
    }
    // A nested chain that loops back to a file already applied finds
    // neither another file nor a built-in: that is a cycle, reported
    // as NotFound here and reworded by the caller that named the base.
    Err(PresetError::NotFound(stem.to_string()))
}

/// One user preset file, for `--list-presets`.
pub struct UserPresetInfo {
    pub name: String,
    pub path: PathBuf,
    pub description: Option<String>,
    /// Module count as `--list-presets` counts built-ins, when the
    /// file (or its built-in base) determines it.
    pub module_count: Option<usize>,
    /// First parse diagnostic, when the file is invalid.
    pub error: Option<String>,
}

/// All user preset files in `dirs`, sorted by name. When two
/// directories hold the same name the earlier directory wins and the
/// shadowed file is not listed.
pub fn list_user_presets(dirs: &[PathBuf]) -> Vec<UserPresetInfo> {
    let mut found: Vec<UserPresetInfo> = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_toml = path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"));
            let Some(name) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|stem| normalize_preset_name(stem) == Some(*stem))
            else {
                continue;
            };
            if !is_toml
                || found
                    .iter()
                    .any(|info: &UserPresetInfo| info.name.eq_ignore_ascii_case(name))
            {
                continue;
            }
            let (description, module_count, error) = match std::fs::read_to_string(&path) {
                Ok(content) => {
                    let cfg = Config::parse_named(&content, &path);
                    let count = if cfg.explicit & explicit::MODULES != 0 {
                        Some(
                            cfg.modules
                                .iter()
                                .filter(|id| {
                                    !matches!(id.as_str(), "title" | "separator" | "break")
                                })
                                .count(),
                        )
                    } else {
                        cfg.preset
                            .as_deref()
                            .and_then(find_preset)
                            .map(|base| base.module_count())
                    };
                    (cfg.description, count, cfg.diagnostics.into_iter().next())
                }
                Err(err) => (None, None, Some(format!("could not read: {err}"))),
            };
            found.push(UserPresetInfo {
                name: name.to_string(),
                path,
                description,
                module_count,
                error,
            });
        }
    }
    found.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    found
}

#[cfg(test)]
mod user_preset_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A throwaway presets directory (the XDG fixture): unique per
    /// test so parallel runs never share files.
    struct TempPresets(PathBuf);

    impl TempPresets {
        fn new(files: &[(&str, &str)]) -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "omnifetch-presets-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            for (name, content) in files {
                std::fs::write(dir.join(name), content).unwrap();
            }
            Self(dir)
        }
        fn dirs(&self) -> Vec<PathBuf> {
            vec![self.0.clone()]
        }
        fn apply(&self, cfg: &mut Config, name: &str) -> Result<AppliedPreset, PresetError> {
            apply_preset_in(cfg, name, &self.dirs(), &mut Vec::new())
        }
    }

    impl Drop for TempPresets {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn user_preset_overlays_settings_and_selects_modules() {
        let presets = TempPresets::new(&[(
            "mine.toml",
            "description = \"Mine\"\ntheme = nord\nborder = true\n\
             modules = [title, os, wm, theme]\n[keys]\nos = \"System\"\n",
        )]);
        let mut cfg = Config::parse("logo = mini\n[keys]\nmemory = \"RAM\"\n");
        let applied = presets.apply(&mut cfg, "mine").ok().unwrap();
        assert_eq!(applied.modules.unwrap(), ["title", "os", "wm", "theme"]);
        assert_eq!(applied.files.len(), 1);
        // Explicit preset settings win; omitted ones inherit.
        assert_eq!(cfg.theme.as_deref(), Some("nord"));
        assert!(cfg.border);
        assert_eq!(cfg.logo, "mini");
        assert_eq!(cfg.keys["os"], "System");
        assert_eq!(cfg.keys["memory"], "RAM");
        // Case-insensitive name and .toml suffix both resolve.
        let mut cfg = Config::default();
        assert!(presets.apply(&mut cfg, "Mine.toml").is_ok());
    }

    #[test]
    fn user_preset_shadows_builtin_of_same_name() {
        let presets = TempPresets::new(&[("modern.toml", "modules = [os, memory]\n")]);
        let mut cfg = Config::default();
        let applied = presets.apply(&mut cfg, "modern").ok().unwrap();
        assert_eq!(applied.modules.unwrap(), ["os", "memory"]);
        // Without the file the built-in answers.
        let empty = TempPresets::new(&[]);
        let mut cfg = Config::default();
        let applied = empty.apply(&mut cfg, "modern").ok().unwrap();
        assert!(applied.modules.unwrap().len() > 10);
        assert!(applied.files.is_empty());
    }

    #[test]
    fn nested_base_preset_and_self_shadow_base() {
        // Tweak the built-in modern: preset = modern inside
        // modern.toml bases on the built-in, not on itself.
        let presets = TempPresets::new(&[(
            "modern.toml",
            "preset = modern\ntheme = dracula\n[keys]\nmemory = \"RAM\"\n",
        )]);
        let mut cfg = Config::default();
        let applied = presets.apply(&mut cfg, "modern").ok().unwrap();
        assert_eq!(
            applied.modules.unwrap(),
            find_preset("modern").unwrap().modules
        );
        assert_eq!(cfg.theme.as_deref(), Some("dracula"));
        assert_eq!(cfg.keys["memory"], "RAM");

        // A cycle between two user files is a diagnostic, not a hang.
        let presets = TempPresets::new(&[
            ("a.toml", "preset = b\ntheme = nord\n"),
            ("b.toml", "preset = a\ntheme = dracula\n"),
        ]);
        let mut cfg = Config::default();
        match presets.apply(&mut cfg, "a") {
            Err(PresetError::Invalid(message)) => {
                assert!(message.contains("unknown base preset"), "{message}")
            }
            _ => panic!("cycle must be invalid"),
        }
    }

    #[test]
    fn settings_only_and_fast_presets() {
        let presets = TempPresets::new(&[
            ("tint.toml", "theme = gruvbox\n"),
            ("quick.toml", "fast = true\ntheme = nord\n"),
        ]);
        let mut cfg = Config::parse("modules = [os, disk]\n");
        let applied = presets.apply(&mut cfg, "tint").ok().unwrap();
        assert!(
            applied.modules.is_none(),
            "settings-only keeps config modules"
        );
        assert_eq!(cfg.modules, ["os", "disk"]);
        assert_eq!(cfg.theme.as_deref(), Some("gruvbox"));

        let mut cfg = Config::default();
        let applied = presets.apply(&mut cfg, "quick").ok().unwrap();
        assert_eq!(
            applied.modules.unwrap(),
            find_preset("minimal").unwrap().modules
        );
    }

    #[test]
    fn broken_missing_and_traversing_presets_diagnose() {
        let presets = TempPresets::new(&[
            ("broken.toml", "modules = [os, nosuchmodule]\n"),
            ("empty.toml", "# nothing here\n"),
        ]);
        let mut cfg = Config::default();
        match presets.apply(&mut cfg, "broken") {
            Err(PresetError::Invalid(message)) => {
                assert!(message.contains("broken.toml:1:"), "{message}");
                assert!(message.contains("nosuchmodule"), "{message}");
            }
            _ => panic!("broken preset must be invalid"),
        }
        match presets.apply(&mut cfg, "empty") {
            Err(PresetError::Invalid(message)) => {
                assert!(message.contains("sets nothing"), "{message}")
            }
            _ => panic!("empty preset must be invalid"),
        }
        assert!(matches!(
            presets.apply(&mut cfg, "imaginary"),
            Err(PresetError::NotFound(_))
        ));
        // Path traversal never leaves the presets directory.
        assert!(matches!(
            presets.apply(&mut cfg, "../config"),
            Err(PresetError::Invalid(_))
        ));
        assert!(matches!(
            presets.apply(&mut cfg, "/etc/passwd"),
            Err(PresetError::Invalid(_))
        ));
    }

    #[test]
    fn list_user_presets_reports_source_data() {
        let presets = TempPresets::new(&[
            (
                "zeta.toml",
                "description = \"Zed\"\nmodules = [title, os, memory]\n",
            ),
            ("alpha.toml", "preset = neofetch\ntheme = nord\n"),
            ("broken.toml", "fast = maybe\n"),
            ("notes.txt", "modules = [os]\n"),
        ]);
        let listed = list_user_presets(&presets.dirs());
        let names: Vec<&str> = listed.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["alpha", "broken", "zeta"]);
        assert_eq!(listed[0].module_count, Some(17)); // neofetch base
        assert!(listed[1].error.is_some());
        assert_eq!(listed[2].description.as_deref(), Some("Zed"));
        assert_eq!(listed[2].module_count, Some(2));
    }

    #[test]
    fn gallery_presets_parse_cleanly() {
        for (name, content) in [
            ("aurora", include_str!("../examples/presets/aurora.toml")),
            ("rice", include_str!("../examples/presets/rice.toml")),
            (
                "workstation",
                include_str!("../examples/presets/workstation.toml"),
            ),
            ("pocket", include_str!("../examples/presets/pocket.toml")),
            ("retro", include_str!("../examples/presets/retro.toml")),
            ("dev", include_str!("../examples/presets/dev.toml")),
        ] {
            let cfg = Config::parse(content);
            assert!(cfg.diagnostics.is_empty(), "{name}: {:?}", cfg.diagnostics);
            assert!(
                cfg.explicit & explicit::MODULES != 0,
                "{name} must select modules"
            );
            assert!(cfg.description.is_some(), "{name} needs a description");
            // No gallery name may shadow a built-in.
            assert!(find_preset(name).is_none(), "{name} shadows a built-in");
        }
    }
}
