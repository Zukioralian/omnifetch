//! Rendering output: side-by-side or top logo, borders, colors, JSON export.
//!
//! Rendering is one pass straight into the caller's output buffer: logo
//! lines stream from the embedded blob (layout metadata is precomputed in
//! the logo index) and info rows are written in place, so there are no
//! intermediate `info_buf`/`logo_buf` copies or span/width vectors.

use std::borrow::Cow;

use crate::config::Config;
use crate::modules::ModuleOutput;
use crate::ui::logos::{self, Logo};
use crate::ui::themes::{Gradient, Theme, find_gradient, find_theme, get_logo, parse_color_spec};

pub struct Renderer<'a> {
    pub border: bool,
    pub border_title_align: &'a str,
    pub logo_mode: &'a str, // "auto", "mini", "none", "top", or a distro id
    pub logo_top: bool,
    pub nerd_only: bool,
    pub no_color: bool,
    pub theme: Option<&'static Theme>,
    pub gradient: Option<&'static Gradient>,
    pub key_style: Cow<'static, str>,
    pub title_style: Cow<'static, str>,
    /// `[style] separator` / `key_width` / `key_padding_left`.
    /// Defaults (`": "`, 0, 0) reproduce the historical output
    /// byte-for-byte.
    pub separator: &'a str,
    pub key_width: usize,
    pub key_padding_left: usize,
    /// `[style] separator_color` as an ANSI style; empty when unset
    /// or color is off, so the default row bytes do not change.
    pub separator_style: Cow<'static, str>,
    /// Per-part title styles (`[style] title_user_color` /
    /// `title_at_color` / `title_host_color`); `None` parts fall
    /// back to `title_style`. All `None` keeps the historical
    /// single-style title rendering byte-for-byte.
    pub title_part_styles: [Option<Cow<'static, str>>; 3],
    /// Prepared image logo replacing the ASCII logo. `None` unless an
    /// image was requested *and* the terminal can show it (see
    /// `ui::image`); the default run never touches this beyond the
    /// `is_some` checks in `write_table`.
    pub image: Option<crate::ui::image::ImageLogo>,
    /// ASCII logo padding from `logo_padding_*` (see `Config`).
    /// Defaults (0 / 3 / 0 / `None`) reproduce the historical layout
    /// byte for byte. Image logos ignore these: their column is the
    /// image itself, sized in cells by `image_cols`/`image_rows`.
    pub logo_padding_left: usize,
    pub logo_padding_right: usize,
    pub logo_padding_top: usize,
    pub logo_padding_bottom: Option<usize>,
    /// `[style] disable_linewrap`: clip long lines at the terminal's
    /// right edge instead of letting the terminal wrap them.
    pub disable_linewrap: bool,
    /// Terminal width in cells when stdout is a terminal, `None` for
    /// pipes, files, JSON and export. `main` fills this with a single
    /// `TIOCGWINSZ` ioctl, and only when a logo may be shown or
    /// linewrap clipping was requested; `None` disables both the
    /// narrow-terminal logo downgrade and the DECAWM escapes, so
    /// non-terminal output is byte-identical to before.
    pub terminal_width: Option<usize>,
}

/// Minimum text-column width a side logo must leave behind. A side
/// logo (plus its padding) is kept only while the terminal is at
/// least `left + logo + right + MIN_TEXT_WIDTH` cells wide; below
/// that the mini logo is tried, and below the mini threshold the
/// logo is dropped entirely. With a typical ~38-cell logo and the
/// default padding that keeps the full logo down to ~81 cells and
/// the mini logo down to ~60.
pub const MIN_TEXT_WIDTH: usize = 40;

/// Which logo variant fits a terminal of a known width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NarrowLogo {
    /// The requested logo fits.
    Requested,
    /// Only the mini variant fits.
    Mini,
    /// Neither fits: render the table without a logo.
    None,
}

/// Cells a logo variant needs: padding plus art, and beside the
/// table also the minimum text column. Above the table only the art
/// itself must fit.
pub fn logo_needed_width(
    padding_left: usize,
    logo_width: usize,
    padding_right: usize,
    top: bool,
) -> usize {
    padding_left
        + logo_width
        + if top {
            0
        } else {
            padding_right + MIN_TEXT_WIDTH
        }
}

/// Pure narrow-terminal choice, split from logo loading so the
/// thresholds are testable without a terminal. `needed_mini` is
/// `None` when the requested logo already is the mini variant.
pub fn narrow_logo_choice(
    terminal_width: usize,
    needed_requested: usize,
    needed_mini: Option<usize>,
) -> NarrowLogo {
    if terminal_width >= needed_requested {
        NarrowLogo::Requested
    } else if needed_mini.is_some_and(|needed| terminal_width >= needed) {
        NarrowLogo::Mini
    } else {
        NarrowLogo::None
    }
}

/// Terminal width in cells, or `None` when stdout is not a terminal
/// (one `TIOCGWINSZ` ioctl; it doubles as the tty check, so no
/// separate `isatty` call is needed).
pub fn terminal_width() -> Option<usize> {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) } == 0;
    (ok && ws.ws_col > 0).then_some(ws.ws_col as usize)
}

#[inline(always)]
fn lerp_ch(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t).round() as u8
}

fn sample_gradient(stops: &[(u8, u8, u8)], t: f32) -> (u8, u8, u8) {
    if stops.is_empty() {
        return (255, 255, 255);
    }
    if stops.len() == 1 || t <= 0.0 {
        return stops[0];
    }
    if t >= 1.0 {
        return *stops.last().unwrap();
    }

    let n = stops.len() - 1;
    let scaled = t * n as f32;
    let idx = scaled.floor() as usize;
    let frac = scaled - idx as f32;
    let c1 = stops[idx];
    let c2 = stops[(idx + 1).min(n)];

    (
        lerp_ch(c1.0, c2.0, frac),
        lerp_ch(c1.1, c2.1, frac),
        lerp_ch(c1.2, c2.2, frac),
    )
}

/// Zero-width and East-Asian-wide ranges, sorted and merged so one binary
/// search replaces the old chain of range checks. Widths are exactly the
/// ones the original `char_cell_width` returned.
const WIDTH_RANGES: &[(u32, u32, u8)] = &[
    (0x0300, 0x036F, 0), // combining marks
    (0x1100, 0x115F, 2),
    (0x1AB0, 0x1AFF, 0),
    (0x1DC0, 0x1DFF, 0),
    (0x200B, 0x200F, 0),
    (0x2028, 0x202E, 0),
    (0x2060, 0x206F, 0),
    (0x2329, 0x232A, 2),
    (0x2E80, 0x303E, 2),
    (0x3040, 0xA4CF, 2),
    (0xAC00, 0xD7A3, 2),
    (0xF900, 0xFAFF, 2),
    (0xFE00, 0xFE0F, 0),
    (0xFE10, 0xFE19, 2),
    (0xFE30, 0xFE6F, 2),
    (0xFF01, 0xFF60, 2),
    (0xFFE0, 0xFFE6, 2),
    (0x1F300, 0x1F64F, 2),
    (0x1F680, 0x1F6FF, 2),
    (0x1F900, 0x1F9FF, 2),
    (0x20000, 0x2FA1F, 2),
    (0xE0100, 0xE01EF, 0),
];

pub fn char_cell_width(c: char) -> usize {
    let cp = c as u32;
    if (0x20..=0x7E).contains(&cp) {
        return 1;
    }
    if cp < 0x20 || (0x7F..0xA0).contains(&cp) {
        return 0;
    }
    if cp < 0x0300 {
        return 1;
    }
    match WIDTH_RANGES.binary_search_by(|&(lo, hi, _)| {
        if cp < lo {
            std::cmp::Ordering::Greater
        } else if cp > hi {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Equal
        }
    }) {
        Ok(idx) => WIDTH_RANGES[idx].2 as usize,
        Err(_) => 1,
    }
}

pub fn string_cell_width(s: &str) -> usize {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut width = 0;

    while i < len {
        #[cfg(target_arch = "x86_64")]
        if i + 16 <= len {
            let all_printable_ascii = unsafe {
                use std::arch::x86_64::*;
                let chunk = _mm_loadu_si128(bytes.as_ptr().add(i) as *const __m128i);
                let lo = _mm_set1_epi8(0x1F);
                let hi = _mm_set1_epi8(0x7F);
                let gt_lo = _mm_cmpgt_epi8(chunk, lo);
                let lt_hi = _mm_cmpgt_epi8(hi, chunk);
                let mask = _mm_movemask_epi8(_mm_and_si128(gt_lo, lt_hi));
                mask == 0xFFFF
            };
            if all_printable_ascii {
                width += 16;
                i += 16;
                continue;
            }
        }
        if bytes[i] == 0x1B {
            i = crate::utils::skip_ansi(bytes, i);
            continue;
        }

        let b = bytes[i];
        if b < 0x80 {
            if (0x20..=0x7E).contains(&b) {
                width += 1;
            }
            i += 1;
        } else {
            let rem = &s[i..];
            if let Some(ch) = rem.chars().next() {
                width += char_cell_width(ch);
                i += ch.len_utf8();
            } else {
                i += 1;
            }
        }
    }

    width
}

#[inline]
fn push_spaces(out: &mut String, mut n: usize) {
    const SPACES: &str = "                                                                                                                                ";
    while n > 0 {
        let chunk = n.min(SPACES.len());
        out.push_str(&SPACES[..chunk]);
        n -= chunk;
    }
}

#[inline]
fn push_dashes(out: &mut String, mut n: usize) {
    // 32 box-drawing dashes (3 bytes each), pushed in chunks instead of
    // one `push(char)` per cell.
    const DASHES: &str = "────────────────────────────────";
    while n > 0 {
        let chunk = n.min(32);
        out.push_str(&DASHES[..chunk * 3]);
        n -= chunk;
    }
}

impl<'a> Renderer<'a> {
    pub fn new(cfg: &'a Config, theme_arg: Option<&str>, gradient_arg: Option<&str>) -> Self {
        let theme = theme_arg.or(cfg.theme.as_deref()).and_then(find_theme);

        let gradient = gradient_arg.and_then(find_gradient);

        let no_color = !cfg.color || crate::utils::env_present(c"NO_COLOR");

        // [style] colors: explicit key_color/title_color win over the
        // theme, the theme wins over the built-in default. Invalid specs
        // fall back (the config checker reports them). Theme/default
        // styles are borrowed statics; only custom or bold-combined
        // styles allocate.
        let custom_key = cfg.key_color.as_deref().and_then(parse_color_spec);
        let key_style: Cow<'static, str> = if no_color {
            Cow::Borrowed("")
        } else if let Some(color) = custom_key {
            if cfg.bold_key {
                Cow::Owned(format!("\x1b[1m{color}"))
            } else {
                Cow::Owned(color)
            }
        } else if let Some(theme) = theme {
            if cfg.bold_key {
                Cow::Owned(format!("\x1b[1m{}", theme.key_color))
            } else {
                Cow::Borrowed(theme.key_color)
            }
        } else if cfg.bold_key {
            Cow::Borrowed("\x1b[1;36m")
        } else {
            Cow::Borrowed("\x1b[36m")
        };
        let title_style: Cow<'static, str> = if no_color {
            Cow::Borrowed("")
        } else if let Some(color) = cfg.title_color.as_deref().and_then(parse_color_spec) {
            Cow::Owned(color)
        } else if let Some(theme) = theme {
            Cow::Borrowed(theme.title_color)
        } else {
            Cow::Borrowed("")
        };
        // Part colours beat `title_color`, which beats the theme:
        // an unset part simply inherits `title_style` at render.
        let part_style = |spec: &Option<String>| -> Option<Cow<'static, str>> {
            if no_color {
                None
            } else {
                spec.as_deref().and_then(parse_color_spec).map(Cow::Owned)
            }
        };
        let title_part_styles = [
            part_style(&cfg.title_user_color),
            part_style(&cfg.title_at_color),
            part_style(&cfg.title_host_color),
        ];

        Self {
            border: cfg.border,
            border_title_align: &cfg.border_title_align,
            logo_mode: &cfg.logo,
            logo_top: false,
            nerd_only: false,
            no_color,
            theme,
            gradient,
            key_style,
            title_style,
            separator: &cfg.separator,
            key_width: cfg.key_width,
            key_padding_left: cfg.key_padding_left,
            separator_style: if no_color {
                Cow::Borrowed("")
            } else if let Some(color) = cfg.separator_color.as_deref().and_then(parse_color_spec) {
                Cow::Owned(color)
            } else {
                Cow::Borrowed("")
            },
            title_part_styles,
            image: None,
            logo_padding_left: cfg.logo_padding_left,
            logo_padding_right: cfg.logo_padding_right,
            logo_padding_top: cfg.logo_padding_top,
            logo_padding_bottom: cfg.logo_padding_bottom,
            disable_linewrap: cfg.disable_linewrap,
            terminal_width: None,
        }
    }

    /// Turns colour off after construction (HTML/SVG export renders
    /// without ANSI and strips any escapes embedded in values, which is
    /// byte-equivalent to stripping a coloured render).
    pub fn disable_color(&mut self) {
        // An image escape must never reach HTML/SVG export either.
        self.image = None;
        self.no_color = true;
        self.key_style = Cow::Borrowed("");
        self.title_style = Cow::Borrowed("");
        self.separator_style = Cow::Borrowed("");
        self.title_part_styles = [None, None, None];
    }

    /// Renders the table into `out`, one line per `\n`, in a single pass.
    pub fn write_table(&self, out: &mut String, distro_id: &str, items: &[ModuleOutput]) {
        // There is no wrapping of our own to disable: long lines are
        // emitted whole and the terminal wraps them, which breaks the
        // side-by-side alignment on the continuation lines.
        // `disable_linewrap` asks the terminal to clip instead
        // (DECAWM off, restored right after the table in the same
        // buffer). Only on a real terminal: pipes, JSON and export
        // never see the escapes.
        let clip = self.disable_linewrap && self.terminal_width.is_some();
        if clip {
            out.push_str("\x1b[?7l");
        }
        self.write_table_inner(out, distro_id, items);
        if clip {
            out.push_str("\x1b[?7h");
        }
    }

    fn write_table_inner(&self, out: &mut String, distro_id: &str, items: &[ModuleOutput]) {
        let (key_style, reset) = self.key_style();

        // A prepared image takes the logo's place wherever the logo
        // would go. `main` only prepares one when the layout shows a
        // logo (or `--image` explicitly overrode `logo = none`), the
        // output is a colour tty and it is not JSON/export; every
        // other run falls through to the ASCII logo below.
        let image = self.image.as_ref();

        if self.logo_mode == "none" && !self.border && image.is_none() {
            for item in items {
                self.append_row(out, item, key_style, reset);
                out.push('\n');
            }
            return;
        }

        let top_logo = self.logo_top || self.logo_mode == "top";

        if self.border {
            // A top logo goes above the frame; a side logo is still
            // suppressed by the border (documented in CONFIG.md).
            if top_logo && (self.logo_mode != "none" || image.is_some()) {
                match image {
                    Some(image) => Self::write_top_image(out, image),
                    None => {
                        if let Some((logo, color)) = self.resolve_logo(distro_id, true) {
                            self.write_top_logo(out, &logo, color, reset);
                        }
                    }
                }
            }
            self.write_border(out, items, key_style, reset);
            return;
        }

        if let Some(image) = image {
            if top_logo {
                Self::write_top_image(out, image);
                for item in items {
                    self.append_row(out, item, key_style, reset);
                    out.push('\n');
                }
            } else {
                // Side-by-side: the escape leaves the cursor at the
                // image origin; spaces reserve the image column on
                // every line, including lines past the image height,
                // exactly like an exhausted ASCII logo. Lines past
                // the last row still advance past the image.
                out.push_str(&image.escape);
                let max_lines = image.rows.max(items.len());
                for line_idx in 0..max_lines {
                    if let Some(item) = items.get(line_idx) {
                        push_spaces(out, image.cols + 3);
                        self.append_row(out, item, key_style, reset);
                    }
                    out.push('\n');
                }
            }
            return;
        }

        let Some((logo, color)) = self.resolve_logo(distro_id, top_logo) else {
            // Narrow terminal: neither the requested nor the mini
            // logo leaves room for the text, so the table stands
            // alone (padding included in the verdict, hence also
            // dropped with the logo).
            for item in items {
                self.append_row(out, item, key_style, reset);
                out.push('\n');
            }
            return;
        };

        if top_logo {
            self.write_top_logo(out, &logo, color, reset);
            for item in items {
                self.append_row(out, item, key_style, reset);
                out.push('\n');
            }
            return;
        }

        // Side-by-side: the logo's max width is known from the index (or
        // computed once for a custom logo), each line's own width comes
        // back from the colourising write, so rows interleave directly.
        // `logo_padding_top` shifts the art down against the rows,
        // `logo_padding_bottom` extends the logo column past the art;
        // both default to the historical layout.
        let max_logo_width = logo.max_width;
        let padding_bottom = self.logo_padding_bottom.unwrap_or(0);
        let logo_span = self.logo_padding_top + logo.line_count + padding_bottom;
        let max_lines = logo_span.max(items.len());
        let mut logo_lines = logo.lines();
        let mut rows = items.iter();
        for line_idx in 0..max_lines {
            let in_logo = line_idx >= self.logo_padding_top
                && line_idx < self.logo_padding_top + logo.line_count;
            let raw = if in_logo { logo_lines.next() } else { None };
            let item = rows.next();
            if max_logo_width > 0 {
                push_spaces(out, self.logo_padding_left);
                let width = match raw {
                    Some(raw) => {
                        let art_idx = line_idx - self.logo_padding_top;
                        self.write_logo_line(
                            out,
                            raw,
                            art_idx,
                            logo.line_count,
                            color,
                            logo.has_dollar,
                        )
                    }
                    None => 0,
                };
                out.push_str(reset);
                push_spaces(
                    out,
                    max_logo_width.saturating_sub(width) + self.logo_padding_right,
                );
                if let Some(item) = item {
                    self.append_row(out, item, key_style, reset);
                }
            } else if let Some(item) = item {
                self.append_row(out, item, key_style, reset);
            }
            out.push('\n');
        }
    }

    fn load_logo_variant(&self, distro_id: &str, mini: bool) -> (Logo, &'static str) {
        let id_for_logo = if matches!(self.logo_mode, "auto" | "mini" | "top") {
            distro_id
        } else {
            self.logo_mode
        };
        let fallback = get_logo(id_for_logo);
        let logo = logos::load_logo(id_for_logo, mini).unwrap_or_else(|| {
            Logo::from_static_lines(if mini { fallback.mini } else { fallback.full })
        });
        let color = self
            .theme
            .map_or(fallback.default_color, |theme| theme.accent_color);
        (logo, color)
    }

    /// The logo to render, after the narrow-terminal downgrade.
    /// Without a known terminal width (pipe, JSON, export, tests)
    /// this is always the requested logo, exactly as before. On a
    /// terminal too narrow for it, the mini variant of the same
    /// distro is tried; if that does not fit either, `None` drops
    /// the logo. An explicitly requested distro ID downgrades the
    /// same way; `logo = mini` can only drop, never upgrade.
    fn resolve_logo(&self, distro_id: &str, top: bool) -> Option<(Logo, &'static str)> {
        let mini = self.logo_mode == "mini";
        let (logo, color) = self.load_logo_variant(distro_id, mini);
        let Some(term_width) = self.terminal_width else {
            return Some((logo, color));
        };
        let needed = |width: usize| {
            logo_needed_width(self.logo_padding_left, width, self.logo_padding_right, top)
        };
        if term_width >= needed(logo.max_width) {
            return Some((logo, color));
        }
        if mini {
            return None;
        }
        let (mini_logo, mini_color) = self.load_logo_variant(distro_id, true);
        match narrow_logo_choice(
            term_width,
            needed(logo.max_width),
            Some(needed(mini_logo.max_width)),
        ) {
            NarrowLogo::Mini => Some((mini_logo, mini_color)),
            // Requested was already ruled out above.
            NarrowLogo::Requested | NarrowLogo::None => None,
        }
    }

    /// Image above the table: the escape leaves the cursor at the
    /// image origin, so `rows` newlines move below the image and one
    /// more leaves the blank separator line the ASCII top logo has.
    fn write_top_image(out: &mut String, image: &crate::ui::image::ImageLogo) {
        out.push_str(&image.escape);
        for _ in 0..=image.rows {
            out.push('\n');
        }
    }

    fn write_top_logo(&self, out: &mut String, logo: &Logo, color: &str, reset: &str) {
        for _ in 0..self.logo_padding_top {
            out.push('\n');
        }
        for (line_idx, raw) in logo.lines().enumerate() {
            push_spaces(out, self.logo_padding_left);
            self.write_logo_line(out, raw, line_idx, logo.line_count, color, logo.has_dollar);
            out.push_str(reset);
            out.push('\n');
        }
        // `logo_padding_right` is the side-layout gap and has no top
        // counterpart (trailing spaces would be invisible). Bottom
        // padding is exact when set; unset keeps the historical one
        // blank separator line under a non-empty logo.
        let blanks = self
            .logo_padding_bottom
            .unwrap_or(usize::from(logo.line_count > 0));
        for _ in 0..blanks {
            out.push('\n');
        }
    }

    /// Writes one logo line (stripped / gradient / colourised) and returns
    /// its visible width, `$<digit>` placeholders excluded.
    fn write_logo_line(
        &self,
        out: &mut String,
        raw: &str,
        line_idx: usize,
        num_lines: usize,
        default_color: &str,
        has_dollar: bool,
    ) -> usize {
        if self.no_color {
            logos::push_stripped(out, raw)
        } else if let Some(grad) = self.gradient {
            if has_dollar && raw.contains('$') {
                logos::push_colorized(out, raw, "")
            } else {
                use std::fmt::Write as _;
                let t = if num_lines <= 1 {
                    0.0
                } else {
                    line_idx as f32 / (num_lines - 1) as f32
                };
                let (r, g, b) = sample_gradient(grad.colors, t);
                let _ = write!(out, "\x1b[38;2;{};{};{}m", r, g, b);
                out.push_str(raw);
                logos::visible_width(raw)
            }
        } else {
            logos::push_colorized(out, raw, default_color)
        }
    }

    /// A key label of `""` or exactly `" "` (from `[keys]`, or a
    /// layout module's empty label) hides the key, the separator
    /// and the left padding: only the value is rendered.
    fn key_hidden(item: &ModuleOutput) -> bool {
        item.key.is_empty() || item.key == " "
    }

    /// Visible width of a row from its raw key/value, without scanning the
    /// styled row (key/title styles and resets contribute nothing). ANSI
    /// embedded in the value itself (colours module, template colours)
    /// is still skipped by `string_cell_width`.
    fn row_width(&self, item: &ModuleOutput) -> usize {
        let key_width = if Self::key_hidden(item) {
            0
        } else if self.nerd_only {
            // Icons keep their historical single trailing space;
            // separator/key_width do not apply to them.
            self.key_padding_left + string_cell_width(&item.key) + 1
        } else {
            self.key_padding_left
                + string_cell_width(&item.key).max(self.key_width)
                + string_cell_width(self.separator)
        };
        key_width + string_cell_width(&item.value)
    }

    fn write_border(&self, out: &mut String, items: &[ModuleOutput], key_style: &str, reset: &str) {
        // Row widths on the stack (recomputed per row only past 96 rows);
        // the frame needs the max before the first row can be written.
        let mut widths = [0usize; 96];
        let cached = items.len() <= widths.len();
        let mut max_width = 0usize;
        for (i, item) in items.iter().enumerate() {
            let width = self.row_width(item);
            if cached {
                widths[i] = width;
            }
            max_width = max_width.max(width);
        }
        let max_width = if items.is_empty() { 40 } else { max_width }.max(30);

        let border_color = if self.no_color {
            ""
        } else if let Some(th) = self.theme {
            th.border_color
        } else {
            "\x1b[38;2;147;153;178m"
        };

        let title_text = " omnifetch ";
        let pad_total = max_width.saturating_sub(title_text.len());
        let (left_pad, right_pad) = match self.border_title_align {
            "center" => (pad_total / 2, pad_total - pad_total / 2),
            "right" => (pad_total, 0),
            _ => (0, pad_total),
        };

        out.push_str(border_color);
        out.push_str("╭─");
        push_dashes(out, left_pad);
        out.push_str(title_text);
        push_dashes(out, right_pad);
        out.push_str("─╮");
        out.push_str(reset);
        out.push('\n');

        for (i, item) in items.iter().enumerate() {
            let width = if cached {
                widths[i]
            } else {
                self.row_width(item)
            };
            let pad = max_width.saturating_sub(width);
            out.push_str(border_color);
            out.push('│');
            out.push_str(reset);
            out.push(' ');
            self.append_row(out, item, key_style, reset);
            out.push(' ');
            push_spaces(out, pad);
            out.push_str(border_color);
            out.push('│');
            out.push_str(reset);
            out.push('\n');
        }

        out.push_str(border_color);
        out.push_str("╰─");
        push_dashes(out, max_width + 2);
        out.push('╯');
        out.push_str(reset);
        out.push('\n');
    }

    fn key_style(&self) -> (&str, &str) {
        if self.no_color {
            ("", "")
        } else {
            (&self.key_style, "\x1b[0m")
        }
    }

    fn append_row(&self, buf: &mut String, item: &ModuleOutput, key_style: &str, reset: &str) {
        if !Self::key_hidden(item) {
            push_spaces(buf, self.key_padding_left);
            if self.nerd_only {
                buf.push_str(&item.key);
                buf.push(' ');
            } else {
                buf.push_str(key_style);
                buf.push_str(&item.key);
                buf.push_str(reset);
                if self.key_width > 0 {
                    let width = string_cell_width(&item.key);
                    if width < self.key_width {
                        push_spaces(buf, self.key_width - width);
                    }
                }
                if self.separator_style.is_empty() {
                    buf.push_str(self.separator);
                } else {
                    buf.push_str(&self.separator_style);
                    buf.push_str(self.separator);
                    buf.push_str(reset);
                }
            }
        }
        if item.id == "title"
            && self.title_part_styles.iter().any(Option::is_some)
            && item.value.contains('@')
        {
            // Colour user / @ / host separately. The value itself
            // stays plain (JSON/export never see these escapes);
            // splitting at the first `@` keeps working whatever
            // produced the title text. A title without `@` (custom
            // template) falls through to the single-style path.
            let (user, rest) = item.value.split_once('@').unwrap();
            let parts = [user, "@", rest];
            for (part, style) in parts.iter().zip(&self.title_part_styles) {
                let style = style.as_deref().unwrap_or(&self.title_style);
                if style.is_empty() {
                    buf.push_str(part);
                } else {
                    buf.push_str(style);
                    buf.push_str(part);
                    buf.push_str(reset);
                }
            }
        } else if item.id == "title" && !self.title_style.is_empty() {
            buf.push_str(&self.title_style);
            buf.push_str(&item.value);
            buf.push_str(reset);
        } else {
            buf.push_str(&item.value);
        }
    }

    fn write_stdout(raw: &[u8]) {
        let mut written = 0;
        while written < raw.len() {
            let n = unsafe {
                crate::utils::raw_sys::sys_write(1, raw.as_ptr().add(written), raw.len() - written)
            };
            if n < 0 {
                if n == -(libc::EINTR as isize) {
                    continue;
                }
                break;
            }
            if n == 0 {
                break;
            }
            written += n as usize;
        }
    }

    pub fn print_table(&self, distro_id: &str, items: &[ModuleOutput]) {
        let mut buf = String::with_capacity(items.len() * 96 + 2048);
        self.write_table(&mut buf, distro_id, items);
        Self::write_stdout(buf.as_bytes());
    }

    pub fn print_json(&self, items: &[ModuleOutput]) {
        let mut buf = String::with_capacity(items.len() * 96 + 4);
        self.write_json(&mut buf, items);
        Self::write_stdout(buf.as_bytes());
    }

    /// JSON keeps its own structure (`name`/`data`): `[style]`
    /// separator/width/padding do not apply, and a hidden key stays
    /// as written (`""` / `" "`) in `name`.
    pub fn write_json(&self, buf: &mut String, items: &[ModuleOutput]) {
        fn quoted(buf: &mut String, text: &str) {
            // Byte scan with segment copies: only ASCII bytes can need
            // escaping, and they are always char boundaries.
            const HEX: &[u8; 16] = b"0123456789abcdef";
            buf.push('"');
            let bytes = text.as_bytes();
            let mut start = 0usize;
            for (i, &b) in bytes.iter().enumerate() {
                let esc: &str = match b {
                    b'"' => "\\\"",
                    b'\\' => "\\\\",
                    b'\n' => "\\n",
                    b'\r' => "\\r",
                    b'\t' => "\\t",
                    0x00..=0x1F => {
                        buf.push_str(&text[start..i]);
                        buf.push_str("\\u00");
                        buf.push(HEX[(b >> 4) as usize] as char);
                        buf.push(HEX[(b & 0xF) as usize] as char);
                        start = i + 1;
                        continue;
                    }
                    _ => continue,
                };
                buf.push_str(&text[start..i]);
                buf.push_str(esc);
                start = i + 1;
            }
            buf.push_str(&text[start..]);
            buf.push('"');
        }

        buf.push_str("[\n");
        for (i, item) in items.iter().enumerate() {
            if i != 0 {
                buf.push_str(",\n");
            }
            buf.push_str("  {\"name\": ");
            quoted(buf, &item.key);
            buf.push_str(", \"data\": ");
            quoted(buf, &item.value);
            buf.push('}');
        }
        buf.push_str("\n]\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn render(config: &str) -> String {
        let cfg = Config::parse(config);
        let renderer = Renderer::new(&cfg, None, None);
        let items = vec![
            ModuleOutput {
                id: "title",
                key: String::new(),
                value: "user@host".into(),
                raw_data: HashMap::new(),
            },
            ModuleOutput {
                id: "os",
                key: "OS".into(),
                value: "TestOS".into(),
                raw_data: HashMap::new(),
            },
        ];
        let mut out = String::new();
        renderer.write_table(&mut out, "ubuntu", &items);
        out
    }

    #[test]
    fn style_colors_and_bold_key_apply() {
        let out = render(
            "logo = none\n[style]\ntheme = dracula\nkey_color = \"#89b4fa\"\ntitle_color = \"#ff0000\"\nbold_key = false\n",
        );
        assert!(
            out.contains("\x1b[38;2;255;0;0muser@host\x1b[0m"),
            "{out:?}"
        );
        assert!(out.contains("\x1b[38;2;137;180;250mOS\x1b[0m"), "{out:?}");
        assert!(
            !out.contains("\x1b[1m"),
            "bold_key=false must not emit bold: {out:?}"
        );
    }

    #[test]
    fn theme_colors_apply_and_bold_key_defaults_on() {
        let out = render("logo = none\n[style]\ntheme = dracula\n");
        // dracula title_color / key_color, bold because bold_key defaults true.
        assert!(
            out.contains("\x1b[38;2;255;121;198muser@host\x1b[0m"),
            "{out:?}"
        );
        assert!(
            out.contains("\x1b[1m\x1b[38;2;189;147;249mOS\x1b[0m"),
            "{out:?}"
        );
    }

    #[test]
    fn no_color_disables_style() {
        let out = render(
            "logo = none\ncolor = false\n[style]\nkey_color = \"#89b4fa\"\ntitle_color = red\n",
        );
        assert!(!out.contains('\x1b'), "{out:?}");
        assert!(out.contains("user@host\nOS: TestOS"), "{out:?}");
    }

    #[test]
    fn named_colors_and_default_key_style() {
        let out = render("logo = none\n[style]\nkey_color = bright_cyan\nbold_key = false\n");
        assert!(out.contains("\x1b[96mOS\x1b[0m"), "{out:?}");
        let default = render("logo = none\n");
        assert!(default.contains("\x1b[1;36mOS\x1b[0m"), "{default:?}");
        assert!(default.contains("user@host\n"), "{default:?}");
    }

    #[test]
    fn top_logo_renders_above_border() {
        let out = render("logo = top\nborder = true\ncolor = false\n");
        let border_at = out.find('╭').expect("border present");
        assert!(border_at > 0, "logo lines must precede the frame: {out:?}");
        assert!(out[..border_at].contains('\n'), "{out:?}");
        let side = render("logo = auto\nborder = true\ncolor = false\n");
        assert!(
            side.starts_with('╭'),
            "side logo stays suppressed: {side:?}"
        );
    }

    #[test]
    fn dollar_logo_alignment_uses_visible_width() {
        // alt_atomic art is full of $N placeholders: the info column must
        // start after the *visible* logo width, not the raw char count.
        let out = render("logo = alt_atomic\ncolor = false\n");
        let logo = crate::ui::logos::load_logo("alt_atomic", false).expect("logo");
        let line = out
            .lines()
            .find(|l| l.contains("OS: TestOS"))
            .expect("os row");
        let prefix = &line[..line.find("OS:").unwrap()];
        assert_eq!(prefix.chars().count(), logo.max_width + 3, "{line:?}");
        assert!(
            logo.max_width < 60,
            "placeholder-inflated width would be ~78"
        );
    }

    #[test]
    fn border_width_ignores_ansi_in_values() {
        let cfg = Config::parse("logo = none\nborder = true\ncolor = false\n");
        let renderer = Renderer::new(&cfg, None, None);
        let items = vec![
            ModuleOutput {
                id: "os",
                key: "OS".into(),
                value: "TestOS".into(),
                raw_data: HashMap::new(),
            },
            ModuleOutput {
                id: "colors",
                key: "Colors".into(),
                value: "\x1b[30m██\x1b[31m██\x1b[0m".into(),
                raw_data: HashMap::new(),
            },
        ];
        let mut out = String::new();
        renderer.write_table(&mut out, "ubuntu", &items);
        let widths: Vec<usize> = out.lines().map(string_cell_width).collect();
        // Top edge and rows align; the bottom edge is one cell wider in
        // the original renderer too (preserved byte-for-byte).
        assert!(
            widths[..3].iter().all(|&w| w == widths[0]),
            "{out:?} {widths:?}"
        );
        assert_eq!(widths[3], widths[0] + 1, "{out:?} {widths:?}");
    }

    fn render_with_image(config: &str, cols: usize, rows: usize, item_count: usize) -> String {
        let cfg = Config::parse(config);
        let mut renderer = Renderer::new(&cfg, None, None);
        renderer.image = Some(crate::ui::image::ImageLogo {
            escape: "<IMG>".to_string(),
            cols,
            rows,
        });
        let items: Vec<ModuleOutput> = (0..item_count)
            .map(|i| ModuleOutput {
                id: "os",
                key: "OS".into(),
                value: format!("v{i}"),
                raw_data: HashMap::new(),
            })
            .collect();
        let mut out = String::new();
        renderer.write_table(&mut out, "ubuntu", &items);
        out
    }

    #[test]
    fn image_side_layout_shorter_and_longer_than_rows() {
        // More rows than the image: every line keeps the image column.
        let out = render_with_image("color = false\n", 10, 2, 3);
        assert_eq!(
            out, "<IMG>             OS: v0\n             OS: v1\n             OS: v2\n",
            "{out:?}"
        );
        // Taller image than the table: trailing lines are bare
        // newlines advancing past the image, no trailing spaces.
        let out = render_with_image("color = false\n", 10, 4, 2);
        assert_eq!(
            out, "<IMG>             OS: v0\n             OS: v1\n\n\n",
            "{out:?}"
        );
        assert_eq!(out.matches('\n').count(), 4);
    }

    #[test]
    fn image_top_and_border_layout() {
        let out = render_with_image("logo = top\ncolor = false\n", 10, 3, 1);
        assert_eq!(out, "<IMG>\n\n\n\nOS: v0\n", "{out:?}");
        // Above the frame when top, suppressed beside the frame.
        let out = render_with_image("logo = top\nborder = true\ncolor = false\n", 10, 2, 1);
        assert!(out.starts_with("<IMG>\n\n\n╭"), "{out:?}");
        let out = render_with_image("border = true\ncolor = false\n", 10, 2, 1);
        assert!(!out.contains("<IMG>"), "{out:?}");
        assert!(out.starts_with('╭'), "{out:?}");
        // Export path: disable_color drops the image entirely.
        let cfg = Config::parse("color = false\n");
        let mut renderer = Renderer::new(&cfg, None, None);
        renderer.image = Some(crate::ui::image::ImageLogo {
            escape: "<IMG>".into(),
            cols: 10,
            rows: 2,
        });
        renderer.disable_color();
        assert!(renderer.image.is_none());
    }

    fn render_cfg(config: &str, terminal_width: Option<usize>) -> String {
        let cfg = Config::parse(config);
        let mut renderer = Renderer::new(&cfg, None, None);
        renderer.terminal_width = terminal_width;
        let items = vec![
            ModuleOutput {
                id: "title",
                key: String::new(),
                value: "user@host".into(),
                raw_data: HashMap::new(),
            },
            ModuleOutput {
                id: "os",
                key: "OS".into(),
                value: "TestOS".into(),
                raw_data: HashMap::new(),
            },
        ];
        let mut out = String::new();
        renderer.write_table(&mut out, "ubuntu", &items);
        out
    }

    #[test]
    fn logo_padding_defaults_match_historical_layout() {
        // Explicit historical values render identically to no config.
        let plain = render_cfg("color = false\n", None);
        let explicit = render_cfg(
            "color = false\nlogo_padding_left = 0\nlogo_padding_right = 3\nlogo_padding_top = 0\n",
            None,
        );
        assert_eq!(plain, explicit);
        let top_plain = render_cfg("logo = top\ncolor = false\n", None);
        let top_explicit = render_cfg(
            "logo = top\ncolor = false\nlogo_padding_left = 0\nlogo_padding_top = 0\n",
            None,
        );
        assert_eq!(top_plain, top_explicit);
    }

    #[test]
    fn logo_padding_side_layout() {
        let logo = crate::ui::logos::load_logo("ubuntu", false).expect("logo");
        // Left shifts art and text column; right widens the gap.
        let out = render_cfg(
            "color = false\nlogo_padding_left = 2\nlogo_padding_right = 5\n",
            None,
        );
        let line = out
            .lines()
            .find(|l| l.contains("OS: TestOS"))
            .expect("os row");
        assert_eq!(
            line.find("OS:").unwrap(),
            2 + logo.max_width + 5,
            "{line:?}"
        );
        assert!(out.lines().all(|l| l.starts_with("  ")), "{out:?}");
        // Right = 0 puts the text right after the logo column.
        let out = render_cfg("color = false\nlogo_padding_right = 0\n", None);
        let line = out
            .lines()
            .find(|l| l.contains("OS: TestOS"))
            .expect("os row");
        assert_eq!(line.find("OS:").unwrap(), logo.max_width, "{line:?}");
        // Top padding shifts the art down against the rows: the first
        // row faces a blank logo column.
        let out = render_cfg("color = false\nlogo_padding_top = 1\n", None);
        let first = out.lines().next().expect("first line");
        assert_eq!(
            first.find("user@host").unwrap(),
            logo.max_width + 3,
            "{first:?}"
        );
        assert!(first[..logo.max_width].trim().is_empty(), "{first:?}");
        // Bottom padding extends the column past the art and the rows.
        let out = render_cfg("color = false\nlogo_padding_bottom = 2\n", None);
        assert_eq!(out.lines().count(), logo.line_count + 2, "{out:?}");
    }

    #[test]
    fn logo_padding_top_layout() {
        let out = render_cfg(
            "logo = top\ncolor = false\nlogo_padding_left = 3\nlogo_padding_top = 2\nlogo_padding_bottom = 0\n",
            None,
        );
        assert!(out.starts_with("\n\n   "), "{out:?}");
        // Bottom = 0 removes the historical blank separator.
        assert!(out.contains("\nuser@host\n"), "{out:?}");
        assert!(!out.contains("\n\nuser@host"), "{out:?}");
        // Bottom = 3 is exact; rows themselves are not indented.
        let out = render_cfg("logo = top\ncolor = false\nlogo_padding_bottom = 3\n", None);
        assert!(out.contains("\n\n\n\nuser@host\nOS: TestOS\n"), "{out:?}");
        // Default top layout keeps exactly one blank separator and
        // shows the distro logo (not a logo literally named "top").
        let out = render_cfg("logo = top\ncolor = false\n", None);
        assert!(out.contains("\n\nuser@host\n"), "{out:?}");
        assert!(!out.contains("\n\n\nuser@host"), "{out:?}");
    }

    #[test]
    fn narrow_terminal_choice_thresholds() {
        // Side: left 0 + logo 38 + right 3 + text 40 = 81.
        assert_eq!(logo_needed_width(0, 38, 3, false), 81);
        // Top: only the art must fit.
        assert_eq!(logo_needed_width(2, 38, 3, true), 40);
        assert_eq!(narrow_logo_choice(81, 81, Some(60)), NarrowLogo::Requested);
        assert_eq!(narrow_logo_choice(80, 81, Some(60)), NarrowLogo::Mini);
        assert_eq!(narrow_logo_choice(60, 81, Some(60)), NarrowLogo::Mini);
        assert_eq!(narrow_logo_choice(59, 81, Some(60)), NarrowLogo::None);
        assert_eq!(narrow_logo_choice(59, 81, None), NarrowLogo::None);
    }

    #[test]
    fn narrow_terminal_downgrades_then_drops_logo() {
        let full = crate::ui::logos::load_logo("ubuntu", false).expect("full logo");
        let mini = crate::ui::logos::load_logo("ubuntu", true).expect("mini logo");
        let needed_full = logo_needed_width(0, full.max_width, 3, false);
        let needed_mini = logo_needed_width(0, mini.max_width, 3, false);
        assert!(needed_mini < needed_full, "mini must be narrower");
        // Wide enough and unknown width (pipe): requested logo.
        let wide = render_cfg("color = false\n", Some(needed_full));
        assert_eq!(wide, render_cfg("color = false\n", None));
        // Between thresholds: mini art, text column after mini width.
        let mid = render_cfg("color = false\n", Some(needed_mini));
        let line = mid
            .lines()
            .find(|l| l.contains("OS: TestOS"))
            .expect("os row");
        assert_eq!(line.find("OS:").unwrap(), mini.max_width + 3, "{line:?}");
        // Below the mini threshold: table alone, no padding column.
        let narrow = render_cfg("color = false\n", Some(needed_mini - 1));
        assert_eq!(narrow, "user@host\nOS: TestOS\n");
        // Explicit mini drops instead of upgrading; top logo drops too.
        let narrow_mini = render_cfg("logo = mini\ncolor = false\n", Some(needed_mini - 1));
        assert_eq!(narrow_mini, "user@host\nOS: TestOS\n");
        // Top layout downgrades to the mini art, then drops it.
        let mid_top = render_cfg("logo = top\ncolor = false\n", Some(full.max_width - 1));
        assert!(mid_top.contains("user@host\nOS: TestOS\n"), "{mid_top:?}");
        assert_ne!(mid_top, render_cfg("logo = top\ncolor = false\n", None));
        let narrow_top = render_cfg("logo = top\ncolor = false\n", Some(mini.max_width - 1));
        assert_eq!(narrow_top, "user@host\nOS: TestOS\n");
    }

    #[test]
    fn disable_linewrap_only_on_terminal() {
        let cfg = "logo = none\ncolor = false\n[style]\ndisable_linewrap = true\n";
        let tty = render_cfg(cfg, Some(80));
        assert_eq!(tty, "\x1b[?7luser@host\nOS: TestOS\n\x1b[?7h");
        // Pipe/export (no terminal width): no escapes, historical bytes.
        let pipe = render_cfg(cfg, None);
        assert_eq!(pipe, "user@host\nOS: TestOS\n");
        // Off by default even on a terminal.
        let plain = render_cfg("logo = none\ncolor = false\n", Some(80));
        assert_eq!(plain, "user@host\nOS: TestOS\n");
    }

    #[test]
    fn separator_key_width_padding_and_hidden_key() {
        // Defaults are the historical bytes.
        assert_eq!(
            render("logo = none\ncolor = false\n"),
            "user@host\nOS: TestOS\n"
        );
        let out = render(
            "logo = none\ncolor = false\n[style]\nseparator = \" -> \"\nkey_width = 6\nkey_padding_left = 2\n",
        );
        assert_eq!(out, "user@host\n  OS     -> TestOS\n", "{out:?}");
        // key_width never truncates a longer key; empty separator works.
        let out = render("logo = none\ncolor = false\n[style]\nseparator = \"\"\nkey_width = 1\n");
        assert_eq!(out, "user@host\nOSTestOS\n", "{out:?}");
        // A key of "" or " " hides key, separator and padding.
        for hidden in ["", " "] {
            let cfg = Config::parse(
                "logo = none\ncolor = false\n[style]\nseparator = \" -> \"\nkey_padding_left = 3\n",
            );
            let renderer = Renderer::new(&cfg, None, None);
            let items = vec![ModuleOutput {
                id: "os",
                key: hidden.into(),
                value: "TestOS".into(),
                raw_data: HashMap::new(),
            }];
            let mut out = String::new();
            renderer.write_table(&mut out, "ubuntu", &items);
            assert_eq!(out, "TestOS\n", "hidden={hidden:?}");
            // JSON keeps its own structure: name as written, no separator.
            let mut json = String::new();
            renderer.write_json(&mut json, &items);
            assert!(json.contains(&format!("\"name\": \"{hidden}\"")), "{json}");
            assert!(!json.contains("->"), "{json}");
        }
        // separator_color colors only the separator; color=false
        // (and NO_COLOR, via the same no_color path) disables it.
        let out =
            render("logo = none\n[style]\nseparator = \" -> \"\nseparator_color = \"#ff0000\"\n");
        assert!(out.contains("\x1b[38;2;255;0;0m -> \x1b[0m"), "{out:?}");
        let out = render("logo = none\ncolor = false\n[style]\nseparator_color = red\n");
        assert!(!out.contains('\x1b'), "{out:?}");
        assert_eq!(out, "user@host\nOS: TestOS\n");
        // Border width accounts for separator/width/padding.
        let out = render(
            "logo = none\nborder = true\ncolor = false\n[style]\nseparator = \" -> \"\nkey_width = 6\nkey_padding_left = 2\n",
        );
        let widths: Vec<usize> = out.lines().map(string_cell_width).collect();
        assert!(
            widths[..3].iter().all(|&w| w == widths[0]),
            "{out:?} {widths:?}"
        );
    }

    #[test]
    fn cell_widths_and_osc_skip() {
        assert_eq!(char_cell_width('a'), 1);
        assert_eq!(char_cell_width('\u{301}'), 0);
        assert_eq!(char_cell_width('漢'), 2);
        assert_eq!(char_cell_width('█'), 1);
        assert_eq!(char_cell_width('\u{e000}'), 1);
        assert_eq!(char_cell_width('\u{1f600}'), 2);
        assert_eq!(char_cell_width('\u{fe0f}'), 0);
        assert_eq!(string_cell_width("\x1b]8;;http://x\x1b\\ab"), 2);
        assert_eq!(string_cell_width("\x1b[31mab\x1b[0m"), 2);
    }

    #[test]
    fn title_part_colors_beat_title_color_and_theme() {
        // user part explicit, @/host inherit title_color.
        let out = render(
            "logo = none\n[style]\ntheme = dracula\ntitle_color = \"#ff0000\"\ntitle_user_color = \"#00ff00\"\n",
        );
        assert!(
            out.contains("\x1b[38;2;0;255;0muser\x1b[0m\x1b[38;2;255;0;0m@\x1b[0m\x1b[38;2;255;0;0mhost\x1b[0m"),
            "{out:?}"
        );
        // No title_color: unset parts inherit the theme colour.
        let out = render("logo = none\n[style]\ntheme = dracula\ntitle_at_color = blue\n");
        assert!(out.contains("\x1b[38;2;255;121;198muser\x1b[0m"), "{out:?}");
        assert!(out.contains("\x1b[34m@\x1b[0m"), "{out:?}");
        // No part colours at all: historical single-style bytes.
        let out = render("logo = none\n[style]\ntitle_color = \"#ff0000\"\n");
        assert!(
            out.contains("\x1b[38;2;255;0;0muser@host\x1b[0m"),
            "{out:?}"
        );
        // Colour off: no escapes even with part colours set.
        let out = render(
            "logo = none\ncolor = false\n[style]\ntitle_user_color = red\ntitle_host_color = blue\n",
        );
        assert!(!out.contains('\x1b'), "{out:?}");
        assert!(out.contains("user@host\n"), "{out:?}");
    }
}
