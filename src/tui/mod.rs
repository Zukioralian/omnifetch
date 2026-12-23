//! `--gen-config`: interactive config wizard on a TTY, fixed example
//! template everywhere else (see CONFIG.md).
//!
//! The wizard is plain std + libc: termios raw mode, ANSI escapes, no
//! dependencies. It only runs when stdin *and* stdout are terminals,
//! the target is a real file (not `-`) and `--gen-config-force` was not
//! given; in every other case the historical behaviour is preserved
//! byte-for-byte (template to stdout / file, line prompt before
//! overwriting), so scripts keep working.
//!
//! The state machine ([`Wizard::handle_key`]), config rendering
//! ([`render_config`]) and frame rendering are pure and unit-tested;
//! only the thin terminal layer at the bottom touches termios. The
//! preview reuses the real [`Renderer`] with placeholder values, so
//! logo/theme/border look exactly like a normal run without collecting
//! any data (and never touching the network).

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::config::Config;
use crate::modules::{ALL_MODULES, ModuleCategory, ModuleInfo, ModuleOutput};
use crate::presets::PRESETS;
use crate::ui::renderer::{Renderer, string_cell_width};
use crate::ui::themes::THEMES;

/// The historical example config, printed/written in non-interactive
/// mode. Kept verbatim: scripts may diff against it.
const SAMPLE_CONFIG: &str = r##"# omnifetch example config (see CONFIG.md)
logo = auto
# image = "~/logo.png"  # image logo on kitty/Ghostty/WezTerm/iTerm2, ASCII elsewhere
# image_cols = 32
# image_rows = 16
# image_protocol = auto  # auto, kitty, iterm2, none
fast = false
cache = true
color = true

modules = [
    title, separator, os, host, kernel, uptime,
    packages, shell, terminal, cpu, gpu, memory, disk, colors
]

[bar]
width = 16
fill = "█"
empty = "░"

[keys]
memory = "RAM"
disk = "Storage"

[style]
theme = dracula
key_color = "#89b4fa"
title_color = "#cba6f7"
bold_key = true

[format]
memory = "{used} / {total} {bar} {pct}%"
disk = "{mount} {used} / {total} ({pct}%)"
"##;

/// Built-in module list used when no preset/modules are configured
/// (mirrors `Config::default`).
const DEFAULT_MODULES: &[&str] = &[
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
    "disk",
    "colors",
];

const LOGO_OPTIONS: &[(&str, &str)] = &[
    ("auto", "built-in ASCII logo for your distro"),
    ("mini", "mini ASCII logo"),
    ("top", "full logo above the table (works with a border)"),
    ("none", "no logo, table only"),
];

const BORDER_OPTIONS: &[(&str, &str)] = &[
    ("none", "no border"),
    ("left", "border, title on the left"),
    ("center", "border, title centered"),
    ("right", "border, title on the right"),
];

const CATEGORIES: &[ModuleCategory] = &[
    ModuleCategory::System,
    ModuleCategory::Visual,
    ModuleCategory::Hardware,
    ModuleCategory::Peripherals,
    ModuleCategory::Network,
    ModuleCategory::SystemDetail,
    ModuleCategory::Content,
    ModuleCategory::Layout,
];

const STEP_NAMES: &[&str] = &["Preset", "Theme", "Logo", "Border", "Modules", "Confirm"];
const STEP_CONFIRM: usize = 5;

// ---------------------------------------------------------------------
// Choices + config rendering (pure)
// ---------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choices {
    /// Preset the module list started from (`None` = built-in default).
    pub preset: Option<&'static str>,
    /// Selected module IDs in output order, deduplicated. Presets with
    /// repeated `break`s keep them only while the list is untouched:
    /// then `preset = …` is written instead of an explicit list.
    pub modules: Vec<&'static str>,
    pub theme: Option<&'static str>,
    pub no_color: bool,
    pub bold_key: bool,
    pub logo: &'static str,
    /// Border title alignment, `None` = no border.
    pub border: Option<&'static str>,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            preset: None,
            modules: DEFAULT_MODULES.to_vec(),
            theme: None,
            no_color: false,
            bold_key: true,
            logo: "auto",
            border: None,
        }
    }
}

impl Choices {
    /// Apply preset option `index` (0 = built-in default list).
    fn apply_preset(&mut self, index: usize) {
        if index == 0 {
            self.preset = None;
            self.modules = DEFAULT_MODULES.to_vec();
        } else if let Some(preset) = PRESETS.get(index - 1) {
            self.preset = Some(preset.name);
            self.modules.clear();
            for id in preset.modules {
                if !self.modules.contains(id) {
                    self.modules.push(id);
                }
            }
        }
    }

    fn toggle_module(&mut self, id: &'static str) {
        if let Some(pos) = self.modules.iter().position(|m| *m == id) {
            self.modules.remove(pos);
        } else {
            // New modules append at the end; the preview shows the
            // resulting order, and the config can be reordered by hand.
            self.modules.push(id);
        }
    }

    /// True when the module list is exactly the chosen preset's, so
    /// the config can say `preset = …` (preserving repeated `break`s).
    fn preset_untouched(&self) -> bool {
        let Some(name) = self.preset else {
            return false;
        };
        let Some(preset) = PRESETS.iter().find(|p| p.name == name) else {
            return false;
        };
        let mut deduped: Vec<&str> = Vec::new();
        for id in preset.modules {
            if !deduped.contains(id) {
                deduped.push(id);
            }
        }
        self.modules == deduped
    }
}

/// Render the config file for `choices`. Only keys the wizard controls
/// are written; everything else stays at its default (see CONFIG.md).
pub fn render_config(choices: &Choices) -> String {
    let mut out = String::with_capacity(512);
    out.push_str("# omnifetch config, generated by `omnifetch --gen-config` (see CONFIG.md)\n");
    out.push_str(&format!("logo = {}\n", choices.logo));
    if choices.no_color {
        out.push_str("color = false\n");
    }
    out.push('\n');
    if choices.preset_untouched() {
        out.push_str(&format!("preset = {}\n", choices.preset.unwrap()));
    } else {
        out.push_str("modules = [\n");
        for chunk in choices.modules.chunks(4) {
            out.push_str("    ");
            out.push_str(&chunk.join(", "));
            out.push_str(",\n");
        }
        out.push_str("]\n");
    }
    if let Some(align) = choices.border {
        out.push_str(&format!(
            "\n[border]\nenabled = true\ntitle_align = {align}\n"
        ));
    }
    let theme = if choices.no_color {
        None
    } else {
        choices.theme
    };
    if theme.is_some() || !choices.bold_key {
        out.push_str("\n[style]\n");
        if let Some(theme) = theme {
            out.push_str(&format!("theme = {theme}\n"));
        }
        if !choices.bold_key {
            out.push_str("bold_key = false\n");
        }
    }
    out
}

// ---------------------------------------------------------------------
// Preview (real renderer, placeholder values, no data collection)
// ---------------------------------------------------------------------

fn placeholder_value(id: &str, no_color: bool) -> String {
    match id {
        "title" => "user@hostname".into(),
        "separator" => "─".repeat(24),
        "break" => String::new(),
        "colors" => {
            if no_color {
                "██".repeat(8)
            } else {
                "\x1b[30m██\x1b[31m██\x1b[32m██\x1b[33m██\x1b[34m██\x1b[35m██\x1b[36m██\x1b[37m██\x1b[0m"
                    .into()
            }
        }
        "os" => "Example OS x86_64".into(),
        "kernel" => "6.12.0".into(),
        "host" => "Example Laptop".into(),
        "uptime" => "2d 4h 13m".into(),
        "packages" => "1234 (pacman)".into(),
        "shell" => "bash 5.2".into(),
        "terminal" => "foot".into(),
        "cpu" => "Example CPU (8) @ 3.40 GHz".into(),
        "gpu" => "Example GPU".into(),
        "memory" => "4.2 GiB / 15.5 GiB".into(),
        "swap" => "0 B / 4.0 GiB".into(),
        "disk" => "/ 120 GiB / 500 GiB".into(),
        "battery" => "87% [Charging]".into(),
        "localip" => "192.168.1.10".into(),
        "resolution" => "1920x1080 @ 60Hz".into(),
        "wm" => "KWin".into(),
        "de" => "KDE Plasma".into(),
        "theme" => "Breeze".into(),
        _ => "—".into(),
    }
}

/// Preview lines for the current choices, rendered by the real
/// [`Renderer`] so logo/theme/border match a normal run.
fn preview_lines(choices: &Choices, distro_id: &str) -> Vec<String> {
    let mut cfg = Config {
        logo: choices.logo.to_string(),
        color: !choices.no_color,
        theme: choices.theme.map(str::to_string),
        bold_key: choices.bold_key,
        border: choices.border.is_some(),
        ..Config::default()
    };
    if let Some(align) = choices.border {
        cfg.border_title_align = align.to_string();
    }
    let renderer = Renderer::new(&cfg, None, None);
    let items: Vec<ModuleOutput> = choices
        .modules
        .iter()
        .map(|id| {
            let info = ALL_MODULES.iter().find(|m| m.id == *id);
            ModuleOutput {
                id,
                key: info.map_or_else(|| id.to_string(), |m| m.default_key.to_string()),
                value: placeholder_value(id, choices.no_color),
                raw_data: HashMap::new(),
            }
        })
        .collect();
    let mut buf = String::new();
    renderer.write_table(&mut buf, distro_id, &items);
    buf.lines().map(str::to_string).collect()
}

/// Distro ID for the preview logo, read once (not per frame).
fn detect_distro_id() -> String {
    if let Ok(content) = fs::read_to_string("/etc/os-release") {
        for line in content.lines() {
            if let Some(id) = line.strip_prefix("ID=") {
                let id = id.trim().trim_matches('"').trim_matches('\'');
                if !id.is_empty() {
                    return id.to_ascii_lowercase();
                }
            }
        }
    }
    "linux".to_string()
}

// ---------------------------------------------------------------------
// Wizard state machine (pure)
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Esc,
    Backspace,
    PageUp,
    PageDown,
    Home,
    End,
    Char(char),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Continue,
    Cancel,
    Write,
}

enum Row {
    Category(ModuleCategory),
    Module(&'static ModuleInfo),
}

pub struct Wizard {
    pub choices: Choices,
    pub step: usize,
    /// Cursor per single-choice step (preset/theme/logo/border).
    cursors: [usize; 4],
    rows: Vec<Row>,
    /// Index into `rows`, always on a module row.
    module_cursor: usize,
    pub target_display: String,
    pub target_exists: bool,
    pub message: Option<String>,
}

impl Wizard {
    pub fn new(target_display: String, target_exists: bool) -> Self {
        let mut rows = Vec::with_capacity(ALL_MODULES.len() + CATEGORIES.len());
        for category in CATEGORIES {
            rows.push(Row::Category(*category));
            for module in ALL_MODULES.iter().filter(|m| m.category == *category) {
                rows.push(Row::Module(module));
            }
        }
        let module_cursor = rows
            .iter()
            .position(|r| matches!(r, Row::Module(_)))
            .unwrap_or(0);
        Self {
            choices: Choices::default(),
            step: 0,
            cursors: [0; 4],
            rows,
            module_cursor,
            target_display,
            target_exists,
            message: None,
        }
    }

    fn option_count(&self, step: usize) -> usize {
        match step {
            0 => PRESETS.len() + 1,
            // default + themes + no color
            1 => THEMES.len() + 2,
            2 => LOGO_OPTIONS.len(),
            3 => BORDER_OPTIONS.len(),
            _ => 0,
        }
    }

    /// Apply the single-choice cursor of `step` to the choices. Called
    /// on every cursor move so the preview is live.
    fn apply_cursor(&mut self, step: usize) {
        let cursor = self.cursors[step];
        match step {
            0 => self.choices.apply_preset(cursor),
            1 => {
                if cursor == 0 {
                    self.choices.theme = None;
                    self.choices.no_color = false;
                } else if cursor <= THEMES.len() {
                    self.choices.theme = Some(THEMES[cursor - 1].name);
                    self.choices.no_color = false;
                } else {
                    self.choices.theme = None;
                    self.choices.no_color = true;
                }
            }
            2 => self.choices.logo = LOGO_OPTIONS[cursor].0,
            3 => {
                self.choices.border = if cursor == 0 {
                    None
                } else {
                    Some(BORDER_OPTIONS[cursor].0)
                };
            }
            _ => {}
        }
    }

    fn move_cursor(&mut self, delta: isize) {
        if self.step < 4 {
            let count = self.option_count(self.step) as isize;
            let old = self.cursors[self.step] as isize;
            let new = (old + delta).clamp(0, count - 1);
            if new != old {
                self.cursors[self.step] = new as usize;
                self.apply_cursor(self.step);
            }
        } else if self.step == 4 {
            self.move_module_cursor(delta);
        }
    }

    fn move_module_cursor(&mut self, delta: isize) {
        let step = delta.signum();
        let mut remaining = delta.unsigned_abs();
        let mut idx = self.module_cursor as isize;
        while remaining > 0 {
            let next = idx + step;
            if next < 0 || next as usize >= self.rows.len() {
                break;
            }
            idx = next;
            if matches!(self.rows[idx as usize], Row::Module(_)) {
                remaining -= 1;
            }
        }
        // Land on a module row even if we stopped on a header at an edge.
        while idx > 0 && matches!(self.rows[idx as usize], Row::Category(_)) {
            idx -= 1;
        }
        self.module_cursor = idx.max(0) as usize;
    }

    fn cursor_to_edge(&mut self, end: bool) {
        if self.step < 4 {
            let target = if end {
                self.option_count(self.step) - 1
            } else {
                0
            };
            if self.cursors[self.step] != target {
                self.cursors[self.step] = target;
                self.apply_cursor(self.step);
            }
        } else if self.step == 4 {
            self.module_cursor = if end {
                self.rows.len() - 1
            } else {
                self.rows
                    .iter()
                    .position(|r| matches!(r, Row::Module(_)))
                    .unwrap_or(0)
            };
        }
    }

    fn current_module(&self) -> Option<&'static ModuleInfo> {
        match self.rows.get(self.module_cursor) {
            Some(Row::Module(info)) => Some(info),
            _ => None,
        }
    }

    /// Toggle every module of the category under the cursor: select
    /// all if any is missing, deselect all otherwise.
    fn toggle_category(&mut self) {
        let Some(info) = self.current_module() else {
            return;
        };
        let category = info.category;
        let ids: Vec<&'static str> = ALL_MODULES
            .iter()
            .filter(|m| m.category == category)
            .map(|m| m.id)
            .collect();
        if ids.iter().all(|id| self.choices.modules.contains(id)) {
            self.choices.modules.retain(|id| !ids.contains(id));
        } else {
            for id in ids {
                if !self.choices.modules.contains(&id) {
                    self.choices.modules.push(id);
                }
            }
        }
    }

    fn next_step(&mut self) -> Action {
        if self.step == 4 && self.choices.modules.is_empty() {
            self.message = Some("Select at least one module (Space toggles).".into());
            return Action::Continue;
        }
        if self.step == STEP_CONFIRM {
            if self.target_exists {
                self.message = Some("File exists — press y to overwrite, q to cancel.".into());
                return Action::Continue;
            }
            return Action::Write;
        }
        self.step += 1;
        Action::Continue
    }

    pub fn handle_key(&mut self, key: Key) -> Action {
        self.message = None;
        match key {
            Key::Esc => return Action::Cancel,
            Key::Char('q') | Key::Char('\x03') | Key::Char('\x04') => return Action::Cancel,
            Key::Up | Key::Char('k') => self.move_cursor(-1),
            Key::Down | Key::Char('j') => self.move_cursor(1),
            Key::PageUp => self.move_cursor(-10),
            Key::PageDown => self.move_cursor(10),
            Key::Home | Key::Char('g') => self.cursor_to_edge(false),
            Key::End | Key::Char('G') => self.cursor_to_edge(true),
            Key::Enter => return self.next_step(),
            // Right/l advance, but never confirm the write itself.
            Key::Right | Key::Char('l') if self.step != STEP_CONFIRM => return self.next_step(),
            Key::Left | Key::Char('h') | Key::Backspace => {
                self.step = self.step.saturating_sub(1);
            }
            Key::Char(' ') | Key::Char('x') if self.step == 4 => {
                if let Some(info) = self.current_module() {
                    self.choices.toggle_module(info.id);
                }
            }
            Key::Char('a') if self.step == 4 => self.toggle_category(),
            Key::Char('b') if self.step == 1 => {
                self.choices.bold_key = !self.choices.bold_key;
            }
            Key::Char('y') if self.step == STEP_CONFIRM => return Action::Write,
            Key::Char('n') if self.step == STEP_CONFIRM => return Action::Cancel,
            _ => {}
        }
        Action::Continue
    }

    // -- option lines for the left pane -------------------------------

    fn option_lines(&self) -> (Vec<String>, usize) {
        let cursor = if self.step < 4 {
            self.cursors[self.step]
        } else {
            0
        };
        let mark = |i: usize| if i == cursor { "› " } else { "  " };
        match self.step {
            0 => {
                let mut lines = vec![format!(
                    "{}default ({} modules) — built-in list",
                    mark(0),
                    DEFAULT_MODULES.len()
                )];
                for (i, preset) in PRESETS.iter().enumerate() {
                    lines.push(format!(
                        "{}{} ({} modules) — {}",
                        mark(i + 1),
                        preset.name,
                        preset.module_count(),
                        preset.description
                    ));
                }
                (lines, cursor)
            }
            1 => {
                let mut lines = vec![format!("{}default colors", mark(0))];
                for (i, theme) in THEMES.iter().enumerate() {
                    lines.push(format!(
                        "{}{}██\x1b[0m {}",
                        mark(i + 1),
                        theme.key_color,
                        theme.name
                    ));
                }
                lines.push(format!(
                    "{}no color (color = false)",
                    mark(THEMES.len() + 1)
                ));
                lines.push(String::new());
                lines.push(format!(
                    "bold keys: {} (press b)",
                    if self.choices.bold_key { "on" } else { "off" }
                ));
                (lines, cursor)
            }
            2 => {
                let mut lines: Vec<String> = LOGO_OPTIONS
                    .iter()
                    .enumerate()
                    .map(|(i, (name, desc))| format!("{}{} — {}", mark(i), name, desc))
                    .collect();
                lines.push(String::new());
                // Image logos are configured via --image or the
                // `image` config key; the wizard does not pick files.
                lines.push("Image logo: use --image <path> or".into());
                lines.push("the `image` key in the config.".into());
                (lines, cursor)
            }
            3 => {
                let mut lines: Vec<String> = BORDER_OPTIONS
                    .iter()
                    .enumerate()
                    .map(|(i, (name, desc))| format!("{}{} — {}", mark(i), name, desc))
                    .collect();
                if self.choices.border.is_some() && matches!(self.choices.logo, "auto" | "mini") {
                    lines.push(String::new());
                    lines.push("Note: a border hides the side logo;".into());
                    lines.push("choose logo = top to keep both.".into());
                }
                (lines, cursor)
            }
            4 => {
                let mut lines = Vec::with_capacity(self.rows.len());
                for (i, row) in self.rows.iter().enumerate() {
                    match row {
                        Row::Category(category) => {
                            lines.push(format!("\x1b[1m── {} ──\x1b[0m", category.name()));
                        }
                        Row::Module(info) => {
                            let checked = self.choices.modules.contains(&info.id);
                            let net = if info.is_network {
                                " (needs --network)"
                            } else {
                                ""
                            };
                            lines.push(format!(
                                "{}[{}] {:<16} {}{}",
                                if i == self.module_cursor {
                                    "› "
                                } else {
                                    "  "
                                },
                                if checked { "x" } else { " " },
                                info.id,
                                info.description,
                                net
                            ));
                        }
                    }
                }
                (lines, self.module_cursor)
            }
            _ => {
                let c = &self.choices;
                let mut lines = vec![
                    format!("preset:  {}", c.preset.unwrap_or("default")),
                    format!(
                        "modules: {}{}",
                        c.modules.len(),
                        if c.preset_untouched() {
                            " (written as preset = …)"
                        } else {
                            ""
                        }
                    ),
                    format!(
                        "theme:   {}",
                        if c.no_color {
                            "no color"
                        } else {
                            c.theme.unwrap_or("default")
                        }
                    ),
                    format!("logo:    {}", c.logo),
                    format!(
                        "border:  {}",
                        c.border
                            .map_or("none".to_string(), |a| format!("yes, title {a}"))
                    ),
                    String::new(),
                    format!("Write to: {}", self.target_display),
                ];
                if self.target_exists {
                    lines.push(String::new());
                    lines.push(
                        "\x1b[1;31mFile already exists and will be overwritten.\x1b[0m".into(),
                    );
                    lines.push("Press y to overwrite, q to cancel.".into());
                } else {
                    lines.push("Press Enter or y to write, q to cancel.".into());
                }
                (lines, 0)
            }
        }
    }

    fn hint(&self) -> &'static str {
        match self.step {
            0 => "↑/↓ or j/k choose · Enter next · q cancel · moving resets the module selection",
            1 => "↑/↓ or j/k choose · b bold keys · Enter next · ← back · q cancel",
            4 => {
                "↑/↓ or j/k move · Space toggle · a toggle category · Enter next · ← back · q cancel"
            }
            STEP_CONFIRM => "y write · ← back · q/Esc cancel without writing",
            _ => "↑/↓ or j/k choose · Enter next · ← back · q cancel",
        }
    }
}

// ---------------------------------------------------------------------
// Frame rendering (pure; ANSI-aware truncation)
// ---------------------------------------------------------------------

/// Truncate to `max` visible cells, preserving ANSI sequences.
fn truncate_ansi(s: &str, max: usize) -> String {
    if string_cell_width(s) <= max {
        return s.to_string();
    }
    let bytes = s.as_bytes();
    let mut out = String::new();
    let mut width = 0usize;
    let mut i = 0usize;
    while i < bytes.len() && width < max {
        if bytes[i] == 0x1B {
            let end = crate::utils::skip_ansi(bytes, i);
            out.push_str(&s[i..end]);
            i = end;
            continue;
        }
        let ch_len = s[i..].chars().next().map_or(1, char::len_utf8);
        let ch_width = string_cell_width(&s[i..i + ch_len]);
        if width + ch_width > max {
            break;
        }
        width += ch_width;
        out.push_str(&s[i..i + ch_len]);
        i += ch_len;
    }
    if out.contains('\x1b') {
        out.push_str("\x1b[0m");
    }
    out
}

fn pad_to(s: &str, width: usize) -> String {
    let visible = string_cell_width(s);
    if visible >= width {
        truncate_ansi(s, width)
    } else {
        format!("{s}{}", " ".repeat(width - visible))
    }
}

/// Window of `lines` of height `height` keeping `cursor` visible.
fn window(lines: &[String], cursor: usize, height: usize) -> Vec<String> {
    if height == 0 {
        return Vec::new();
    }
    let start = if lines.len() <= height {
        0
    } else {
        cursor.saturating_sub(height / 2).min(lines.len() - height)
    };
    lines[start..(start + height).min(lines.len())].to_vec()
}

fn render_frame(wizard: &Wizard, distro_id: &str, width: usize, height: usize) -> String {
    let width = width.max(20);
    let height = height.max(8);
    let body_height = height - 4; // header, tabs, hint, message/path

    let (options, cursor) = wizard.option_lines();
    let preview = if wizard.step == STEP_CONFIRM {
        let mut lines = vec!["\x1b[1mGenerated config:\x1b[0m".to_string()];
        lines.extend(render_config(&wizard.choices).lines().map(str::to_string));
        lines
    } else {
        let mut lines = vec!["\x1b[1mPreview (placeholder values):\x1b[0m".to_string()];
        lines.extend(preview_lines(&wizard.choices, distro_id));
        lines
    };

    let mut out_lines: Vec<String> = Vec::with_capacity(height);
    out_lines.push(truncate_ansi(
        &format!(
            "\x1b[1momnifetch --gen-config\x1b[0m  →  {}",
            wizard.target_display
        ),
        width,
    ));
    let tabs: Vec<String> = STEP_NAMES
        .iter()
        .enumerate()
        .map(|(i, name)| {
            if i == wizard.step {
                format!("\x1b[1;7m {} {} \x1b[0m", i + 1, name)
            } else {
                format!(" {} {} ", i + 1, name)
            }
        })
        .collect();
    out_lines.push(truncate_ansi(&tabs.join("·"), width));

    if width >= 104 {
        let left_w = 46usize;
        let right_w = width - left_w - 3;
        let left = window(&options, cursor, body_height);
        let mut right = preview;
        if right.len() > body_height {
            let hidden = right.len() - body_height + 1;
            right.truncate(body_height - 1);
            right.push(format!("… (+{hidden} more lines)"));
        }
        for i in 0..body_height {
            let l = left.get(i).map_or("", String::as_str);
            let r = right.get(i).map_or("", String::as_str);
            out_lines.push(format!(
                "{} │ {}",
                pad_to(l, left_w),
                truncate_ansi(r, right_w)
            ));
        }
    } else {
        let options_height = (body_height * 55 / 100).max(3).min(body_height - 2);
        let preview_height = body_height - options_height;
        for line in window(&options, cursor, options_height) {
            out_lines.push(truncate_ansi(&line, width));
        }
        while out_lines.len() < 2 + options_height {
            out_lines.push(String::new());
        }
        let mut right = preview;
        if right.len() > preview_height {
            let hidden = right.len() - preview_height + 1;
            right.truncate(preview_height - 1);
            right.push(format!("… (+{hidden} more lines)"));
        }
        for line in right {
            out_lines.push(truncate_ansi(&line, width));
        }
        while out_lines.len() < 2 + body_height {
            out_lines.push(String::new());
        }
    }

    out_lines.push(truncate_ansi(wizard.hint(), width));
    out_lines.push(truncate_ansi(
        wizard.message.as_deref().unwrap_or(""),
        width,
    ));
    out_lines.truncate(height);
    out_lines.join("\r\n")
}

// ---------------------------------------------------------------------
// Terminal layer: raw mode with guaranteed restore
// ---------------------------------------------------------------------

static ORIGINAL_TERMIOS: OnceLock<libc::termios> = OnceLock::new();
static TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Restore cooked mode + main screen. Safe to call repeatedly and from
/// a signal handler / panic hook: only `write` + `tcsetattr`.
fn restore_terminal() {
    if TERMINAL_ACTIVE.swap(false, Ordering::SeqCst) {
        const SEQ: &[u8] = b"\x1b[?25h\x1b[?1049l";
        unsafe {
            libc::write(libc::STDOUT_FILENO, SEQ.as_ptr().cast(), SEQ.len());
            if let Some(original) = ORIGINAL_TERMIOS.get() {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, original);
            }
        }
    }
}

extern "C" fn on_signal(sig: libc::c_int) {
    restore_terminal();
    unsafe { libc::_exit(128 + sig) }
}

struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> Option<Self> {
        unsafe {
            let mut original: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(libc::STDIN_FILENO, &mut original) != 0 {
                return None;
            }
            let _ = ORIGINAL_TERMIOS.set(original);
            // Panic hook: release builds use panic=abort, so Drop may
            // never run; restore before the original hook prints.
            static HOOK: OnceLock<()> = OnceLock::new();
            HOOK.get_or_init(|| {
                let previous = std::panic::take_hook();
                std::panic::set_hook(Box::new(move |info| {
                    restore_terminal();
                    previous(info);
                }));
            });
            for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = on_signal as *const () as usize;
                libc::sigemptyset(&mut action.sa_mask);
                libc::sigaction(sig, &action, std::ptr::null_mut());
            }
            let mut raw = original;
            raw.c_iflag &= !(libc::BRKINT | libc::ICRNL | libc::INPCK | libc::ISTRIP | libc::IXON);
            raw.c_oflag &= !libc::OPOST;
            raw.c_cflag |= libc::CS8;
            raw.c_lflag &= !(libc::ECHO | libc::ICANON | libc::IEXTEN | libc::ISIG);
            raw.c_cc[libc::VMIN] = 1;
            raw.c_cc[libc::VTIME] = 0;
            if libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw) != 0 {
                return None;
            }
            TERMINAL_ACTIVE.store(true, Ordering::SeqCst);
            const SEQ: &[u8] = b"\x1b[?1049h\x1b[?25l\x1b[2J";
            libc::write(libc::STDOUT_FILENO, SEQ.as_ptr().cast(), SEQ.len());
        }
        Some(Self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

fn terminal_size() -> (usize, usize) {
    unsafe {
        let mut ws: libc::winsize = std::mem::zeroed();
        if libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) == 0
            && ws.ws_col > 0
            && ws.ws_row > 0
        {
            return (ws.ws_col as usize, ws.ws_row as usize);
        }
    }
    (80, 24)
}

fn read_byte(timeout_ms: i32) -> Option<u8> {
    unsafe {
        let mut pfd = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        if libc::poll(&mut pfd, 1, timeout_ms) <= 0 {
            return None;
        }
        let mut buf = [0u8; 1];
        if libc::read(libc::STDIN_FILENO, buf.as_mut_ptr().cast(), 1) == 1 {
            Some(buf[0])
        } else {
            None
        }
    }
}

/// Read one key. `None` on EOF/error (treated as cancel).
fn read_key() -> Option<Key> {
    let byte = read_byte(-1)?;
    Some(match byte {
        b'\r' | b'\n' => Key::Enter,
        0x7F | 0x08 => Key::Backspace,
        0x1B => {
            // Escape sequence or a bare Esc: peek briefly for more.
            let Some(next) = read_byte(25) else {
                return Some(Key::Esc);
            };
            if next != b'[' && next != b'O' {
                return Some(Key::Esc);
            }
            let mut params = Vec::new();
            loop {
                let Some(b) = read_byte(25) else {
                    return Some(Key::Esc);
                };
                if (0x40..=0x7E).contains(&b) {
                    return Some(match (params.as_slice(), b) {
                        (_, b'A') => Key::Up,
                        (_, b'B') => Key::Down,
                        (_, b'C') => Key::Right,
                        (_, b'D') => Key::Left,
                        (_, b'H') => Key::Home,
                        (_, b'F') => Key::End,
                        (_, b'Z') => Key::Left, // Shift-Tab: previous step
                        (b"5", b'~') => Key::PageUp,
                        (b"6", b'~') => Key::PageDown,
                        (b"1" | b"7", b'~') => Key::Home,
                        (b"4" | b"8", b'~') => Key::End,
                        _ => Key::Esc,
                    });
                }
                params.push(b);
                if params.len() > 8 {
                    return Some(Key::Esc);
                }
            }
        }
        _ if byte < 0x80 => Key::Char(byte as char),
        _ => {
            // UTF-8 lead byte: swallow continuations, ignore the char.
            let extra = if byte >= 0xF0 {
                3
            } else if byte >= 0xE0 {
                2
            } else {
                1
            };
            for _ in 0..extra {
                let _ = read_byte(25);
            }
            Key::Char('\0')
        }
    })
}

fn run_wizard(path: &Path) -> Option<Choices> {
    let _guard = TerminalGuard::enter()?;
    let distro_id = detect_distro_id();
    let mut wizard = Wizard::new(path.display().to_string(), path.exists());
    let stdout = io::stdout();
    loop {
        let (width, height) = terminal_size();
        let frame = render_frame(&wizard, &distro_id, width, height);
        {
            let mut lock = stdout.lock();
            // Home, draw, clear each line end + everything below.
            let _ = write!(
                lock,
                "\x1b[H{}\x1b[K\x1b[J",
                frame.replace("\r\n", "\x1b[K\r\n")
            );
            let _ = lock.flush();
        }
        let key = read_key()?;
        match wizard.handle_key(key) {
            Action::Continue => {}
            Action::Cancel => return None,
            Action::Write => return Some(wizard.choices),
        }
    }
    // TerminalGuard restores cooked mode + main screen on drop, also
    // on the early returns above; panic/signal paths restore via the
    // hook/handler installed in `enter`.
}

// ---------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------

fn resolve_target(target_path: &Path) -> Option<PathBuf> {
    let target_bytes = target_path.as_os_str().as_bytes();
    if target_bytes == b"-" {
        None
    } else if target_bytes.starts_with(b"~/") {
        match std::env::var_os("HOME") {
            Some(home) => {
                let mut path = home.into_vec();
                path.push(b'/');
                path.extend_from_slice(&target_bytes[2..]);
                Some(PathBuf::from(OsString::from_vec(path)))
            }
            None => Some(target_path.to_path_buf()),
        }
    } else {
        Some(target_path.to_path_buf())
    }
}

fn write_config(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if fs::write(path, content).is_ok() {
        println!("Configuration saved to {}", path.display());
    } else {
        eprintln!("Failed to write configuration to {}", path.display());
    }
}

/// Historical non-interactive behaviour: write/print the fixed sample,
/// asking (line prompt) only before overwriting without `force`.
fn run_template(path: Option<&Path>, force: bool) {
    let Some(path) = path else {
        print!("{SAMPLE_CONFIG}");
        return;
    };
    if path.exists() && !force {
        print!("File {} already exists. Overwrite? (y/N): ", path.display());
        let _ = io::stdout().flush();
        let mut line = String::new();
        let _ = io::stdin().read_line(&mut line);
        if !line.trim().eq_ignore_ascii_case("y") {
            println!("Cancelled.");
            return;
        }
    }
    write_config(path, SAMPLE_CONFIG);
}

fn interactive_possible() -> bool {
    // Both ends must be terminals (piped stdin/stdout keeps the old
    // scriptable behaviour), and dumb terminals get the template.
    (unsafe { libc::isatty(libc::STDIN_FILENO) == 1 && libc::isatty(libc::STDOUT_FILENO) == 1 })
        && std::env::var_os("TERM").is_some_and(|term| term != "dumb")
}

pub fn run_generator(target_path: &Path, force: bool) {
    let resolved = resolve_target(target_path);
    // Wizard only for a real file on a real terminal without force.
    // `--gen-config -`, `--gen-config-force` and any non-TTY run keep
    // the exact historical template behaviour.
    if !force
        && interactive_possible()
        && let Some(path) = resolved.as_deref()
    {
        let existed = path.exists();
        match run_wizard(path) {
            Some(choices) => {
                // If the file appeared while the wizard was open, it
                // was not part of the confirmation: ask the old way.
                if !existed && path.exists() {
                    print!("File {} already exists. Overwrite? (y/N): ", path.display());
                    let _ = io::stdout().flush();
                    let mut line = String::new();
                    let _ = io::stdin().read_line(&mut line);
                    if !line.trim().eq_ignore_ascii_case("y") {
                        println!("Cancelled.");
                        return;
                    }
                }
                write_config(path, &render_config(&choices));
            }
            None => println!("Cancelled."),
        }
        return;
    }
    run_template(resolved.as_deref(), force);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wizard(exists: bool) -> Wizard {
        Wizard::new("/tmp/omnifetch-test/config.toml".into(), exists)
    }

    fn keys(w: &mut Wizard, keys: &[Key]) -> Action {
        let mut action = Action::Continue;
        for key in keys {
            action = w.handle_key(*key);
        }
        action
    }

    #[test]
    fn default_config_round_trips() {
        let text = render_config(&Choices::default());
        let cfg = Config::parse(&text);
        assert!(cfg.diagnostics.is_empty(), "{text}\n{:?}", cfg.diagnostics);
        assert_eq!(cfg.logo, "auto");
        assert_eq!(cfg.modules, DEFAULT_MODULES);
        assert!(cfg.theme.is_none() && cfg.color && !cfg.border);
    }

    #[test]
    fn untouched_preset_is_written_as_preset() {
        let mut choices = Choices::default();
        // sysprint has repeated `break`s; untouched it stays a preset.
        let index = PRESETS.iter().position(|p| p.name == "sysprint").unwrap() + 1;
        choices.apply_preset(index);
        let text = render_config(&choices);
        assert!(text.contains("preset = sysprint"), "{text}");
        assert!(!text.contains("modules ="), "{text}");
        let cfg = Config::parse(&text);
        assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);
        assert_eq!(cfg.preset.as_deref(), Some("sysprint"));

        // One toggle and it becomes an explicit, deduplicated list.
        choices.toggle_module("wifi");
        let text = render_config(&choices);
        assert!(text.contains("modules = ["), "{text}");
        assert!(text.contains("wifi"), "{text}");
        let cfg = Config::parse(&text);
        assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);
        assert_eq!(cfg.modules, choices.modules);
    }

    #[test]
    fn style_choices_round_trip() {
        let choices = Choices {
            theme: Some("dracula"),
            bold_key: false,
            logo: "top",
            border: Some("center"),
            ..Choices::default()
        };
        let text = render_config(&choices);
        let cfg = Config::parse(&text);
        assert!(cfg.diagnostics.is_empty(), "{text}\n{:?}", cfg.diagnostics);
        assert_eq!(cfg.theme.as_deref(), Some("dracula"));
        assert!(!cfg.bold_key && cfg.border);
        assert_eq!(cfg.border_title_align, "center");
        assert_eq!(cfg.logo, "top");

        let no_color = Choices {
            no_color: true,
            theme: Some("nord"),
            ..Choices::default()
        };
        let text = render_config(&no_color);
        assert!(text.contains("color = false"), "{text}");
        assert!(
            !text.contains("theme ="),
            "no-color must drop the theme: {text}"
        );
    }

    #[test]
    fn wizard_flow_preset_theme_logo_border_modules() {
        let mut w = wizard(false);
        // Preset: default -> minimal.
        assert_eq!(keys(&mut w, &[Key::Down]), Action::Continue);
        assert_eq!(w.choices.preset, Some("minimal"));
        // Enter through theme/logo/border without changes.
        keys(&mut w, &[Key::Enter, Key::Enter, Key::Enter, Key::Enter]);
        assert_eq!(w.step, 4);
        // Toggle the first module row (os) off, then finish.
        assert_eq!(w.current_module().unwrap().id, "os");
        keys(&mut w, &[Key::Char(' ')]);
        assert!(!w.choices.modules.contains(&"os"));
        assert_eq!(keys(&mut w, &[Key::Enter]), Action::Continue);
        assert_eq!(w.step, STEP_CONFIRM);
        assert_eq!(keys(&mut w, &[Key::Enter]), Action::Write);
    }

    #[test]
    fn wizard_cancel_and_back() {
        let mut w = wizard(false);
        keys(&mut w, &[Key::Enter, Key::Enter]);
        assert_eq!(w.step, 2);
        keys(&mut w, &[Key::Left]);
        assert_eq!(w.step, 1);
        assert_eq!(keys(&mut w, &[Key::Char('q')]), Action::Cancel);

        let mut w = wizard(false);
        assert_eq!(keys(&mut w, &[Key::Esc]), Action::Cancel);
    }

    #[test]
    fn overwrite_needs_explicit_y() {
        let mut w = wizard(true);
        for _ in 0..5 {
            keys(&mut w, &[Key::Enter]);
        }
        assert_eq!(w.step, STEP_CONFIRM);
        // Enter alone must not overwrite an existing file.
        assert_eq!(keys(&mut w, &[Key::Enter]), Action::Continue);
        assert!(w.message.as_deref().unwrap().contains("press y"));
        assert_eq!(keys(&mut w, &[Key::Char('y')]), Action::Write);
    }

    #[test]
    fn empty_module_selection_is_blocked() {
        let mut w = wizard(false);
        for _ in 0..4 {
            keys(&mut w, &[Key::Enter]);
        }
        w.choices.modules.clear();
        assert_eq!(keys(&mut w, &[Key::Enter]), Action::Continue);
        assert_eq!(w.step, 4);
        assert!(w.message.is_some());
    }

    #[test]
    fn module_cursor_skips_categories_and_toggles_category() {
        let mut w = wizard(false);
        for _ in 0..4 {
            keys(&mut w, &[Key::Enter]);
        }
        keys(&mut w, &[Key::Char('G')]);
        assert_eq!(w.current_module().unwrap().id, "colors");
        keys(&mut w, &[Key::Char('g')]);
        assert_eq!(w.current_module().unwrap().id, "os");
        // 'a' on System selects the whole category, again deselects it.
        keys(&mut w, &[Key::Char('a')]);
        assert!(w.choices.modules.contains(&"version"));
        keys(&mut w, &[Key::Char('a')]);
        assert!(!w.choices.modules.contains(&"os"));
    }

    #[test]
    fn preview_uses_real_renderer() {
        let plain = preview_lines(
            &Choices {
                logo: "none",
                no_color: true,
                ..Choices::default()
            },
            "void",
        )
        .join("\n");
        assert!(plain.contains("user@hostname"), "{plain}");
        assert!(plain.contains("OS: Example OS"), "{plain}");
        assert!(
            !plain.contains('\x1b'),
            "no-color preview must be plain: {plain:?}"
        );

        let bordered = preview_lines(
            &Choices {
                logo: "top",
                border: Some("left"),
                ..Choices::default()
            },
            "void",
        )
        .join("\n");
        assert!(bordered.contains('╭'), "{bordered}");
        // Top logo renders above the frame.
        assert!(bordered.find('╭').unwrap() > 0, "{bordered}");

        let themed = preview_lines(
            &Choices {
                logo: "none",
                theme: Some("dracula"),
                ..Choices::default()
            },
            "void",
        )
        .join("\n");
        assert!(themed.contains("\x1b[38;2;189;147;249m"), "{themed:?}");
    }

    #[test]
    fn frame_fits_terminal() {
        let mut w = wizard(true);
        for (width, height) in [(120, 40), (80, 24), (40, 12)] {
            for _ in 0..6 {
                let frame = render_frame(&w, "void", width, height);
                let lines: Vec<&str> = frame.split("\r\n").collect();
                assert_eq!(lines.len(), height, "{width}x{height} step {}", w.step);
                for line in lines {
                    assert!(
                        string_cell_width(line) <= width,
                        "{width}x{height} step {}: {line:?}",
                        w.step
                    );
                }
                w.handle_key(Key::Enter);
            }
            w = wizard(true);
        }
        // Confirm frame shows the target path and overwrite warning.
        for _ in 0..5 {
            w.handle_key(Key::Enter);
        }
        let frame = render_frame(&w, "void", 120, 40);
        assert!(frame.contains("/tmp/omnifetch-test/config.toml"), "{frame}");
        assert!(frame.contains("already exists"), "{frame}");
        assert!(frame.contains("Generated config:"), "{frame}");
    }

    #[test]
    fn sample_template_unchanged() {
        assert!(SAMPLE_CONFIG.contains("theme = dracula"));
        assert!(SAMPLE_CONFIG.contains("[format]"));
        let cfg = Config::parse(SAMPLE_CONFIG);
        assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);
    }
}
