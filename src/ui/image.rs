//! Image logos: hand the image file to the terminal, no decoder.
//!
//! Two protocols are supported, both of which let the terminal decode
//! the image itself:
//!
//! * kitty graphics protocol (kitty, Ghostty, WezTerm): APC `_G`
//!   sequences, PNG transmitted directly (`f=100,t=d`) as base64 in
//!   4096-byte chunks. Direct transmission is used instead of the
//!   file-path form (`t=f`) so the logo also works over SSH and does
//!   not race with the file being moved or deleted after we print.
//! * iTerm2 inline images (iTerm2, WezTerm): OSC 1337 `File=` with
//!   base64 payload; the terminal decodes PNG/JPEG/GIF itself.
//!
//! Sixel is deliberately not implemented: it needs the pixels, i.e. a
//! PNG/JPEG decoder, which this project does not carry (libc + std
//! only). Terminals that only speak sixel (foot, mlterm, ...) get the
//! regular ASCII logo, as does every unsupported or non-tty output.
//!
//! This module is only touched when an image was actually requested
//! (`--image` or the `image` config key); the default run performs no
//! extra environment lookups, `isatty` calls or file reads.

use std::path::{Path, PathBuf};

/// Largest image we will read and base64-encode. A logo bigger than
/// this is a mistake, not a logo; it falls back to ASCII.
const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
/// Default image width in terminal cells when neither dimension is set.
const DEFAULT_COLS: usize = 32;
pub const MAX_COLS: usize = 200;
pub const MAX_ROWS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Kitty,
    Iterm2,
}

/// What the user asked for (`--image-protocol` / `image_protocol`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProtocolChoice {
    #[default]
    Auto,
    Kitty,
    Iterm2,
    /// Explicitly off: always the ASCII logo.
    None,
}

impl ProtocolChoice {
    pub fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "kitty" => Some(Self::Kitty),
            "iterm2" | "iterm" => Some(Self::Iterm2),
            "none" | "off" => Some(Self::None),
            _ => None,
        }
    }
}

/// A prepared image logo: the escape sequence to emit at the logo
/// origin plus the cell rectangle it occupies. After the sequence the
/// cursor is back at the origin (kitty `C=1`; iTerm2 is normalized
/// with a cursor-up), so the renderer lays text out with plain spaces
/// and newlines exactly as it does for the ASCII logo.
#[derive(Debug, Clone)]
pub struct ImageLogo {
    pub escape: String,
    pub cols: usize,
    pub rows: usize,
}

/// Why an explicitly requested image was not used. Intentional
/// suppression (pipe, JSON/export, `NO_COLOR`, protocol `none`) is
/// `Ok(None)` from [`prepare`], not an error: the ASCII logo is the
/// documented output there and warning would be noise.
#[derive(Debug)]
pub enum ImageError {
    UnsupportedTerminal,
    Unreadable(PathBuf, std::io::Error),
    TooLarge(PathBuf),
    /// Terminal cannot decode this format without our help (e.g. a
    /// JPEG on the kitty protocol, which only takes PNG directly).
    UnsupportedFormat(PathBuf, Protocol),
}

impl std::fmt::Display for ImageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedTerminal => {
                write!(f, "terminal does not support kitty/iTerm2 images")
            }
            Self::Unreadable(path, err) => {
                write!(f, "could not read image {}: {err}", path.display())
            }
            Self::TooLarge(path) => write!(
                f,
                "image {} is larger than {} MiB",
                path.display(),
                MAX_IMAGE_BYTES / (1024 * 1024)
            ),
            Self::UnsupportedFormat(path, Protocol::Kitty) => write!(
                f,
                "image {} is not a PNG (the kitty protocol transmits PNG only)",
                path.display()
            ),
            Self::UnsupportedFormat(path, Protocol::Iterm2) => {
                write!(f, "image {} is not a PNG, JPEG or GIF", path.display())
            }
        }
    }
}

/// Detect an image-capable terminal from the environment. `get` is
/// injected so tests do not mutate the process environment.
///
/// Inside tmux the outer terminal is not reliably visible and image
/// escapes need DCS passthrough, so auto-detection declines; an
/// explicit protocol choice still works there (see [`wrap_tmux`]).
pub fn detect_protocol(get: impl Fn(&str) -> Option<String>) -> Option<Protocol> {
    if get("TMUX").is_some_and(|v| !v.is_empty()) {
        return None;
    }
    let term = get("TERM").unwrap_or_default().to_ascii_lowercase();
    let term_program = get("TERM_PROGRAM").unwrap_or_default();
    if get("KITTY_WINDOW_ID").is_some_and(|v| !v.is_empty())
        || term.contains("kitty")
        || get("GHOSTTY_RESOURCES_DIR").is_some_and(|v| !v.is_empty())
        || term.contains("ghostty")
        || term_program.eq_ignore_ascii_case("ghostty")
        // WezTerm speaks both; kitty gives us exact cell sizing and
        // cursor control, so prefer it.
        || term_program.eq_ignore_ascii_case("WezTerm")
    {
        return Some(Protocol::Kitty);
    }
    if term_program.eq_ignore_ascii_case("iTerm.app")
        || get("LC_TERMINAL").is_some_and(|v| v.eq_ignore_ascii_case("iTerm2"))
    {
        return Some(Protocol::Iterm2);
    }
    None
}

fn env_get(name: &str) -> Option<String> {
    let cname = std::ffi::CString::new(name).ok()?;
    crate::utils::env_string(&cname)
}

/// Resolve the requested choice to a concrete protocol.
fn resolve(choice: ProtocolChoice, get: impl Fn(&str) -> Option<String>) -> Option<Protocol> {
    match choice {
        ProtocolChoice::Auto => detect_protocol(get),
        ProtocolChoice::Kitty => Some(Protocol::Kitty),
        ProtocolChoice::Iterm2 => Some(Protocol::Iterm2),
        ProtocolChoice::None => None,
    }
}

/// `~/...` expansion, matching `--gen-config` and friends.
fn expand_home(path: &Path) -> PathBuf {
    let bytes = std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str());
    if (bytes == b"~" || bytes.starts_with(b"~/"))
        && let Some(home) = std::env::var_os("HOME")
    {
        let mut expanded = PathBuf::from(home);
        if bytes.len() > 2 {
            expanded.push(std::ffi::OsStr::from_bytes(&bytes[2..]));
        }
        return expanded;
    }
    path.to_path_buf()
}

use std::os::unix::ffi::OsStrExt as _;

/// PNG pixel size from the IHDR chunk (no decoding: width/height are
/// big-endian u32s at fixed offsets). Used only to derive a missing
/// cell dimension so the logo is not stretched.
fn png_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if data.len() < 24 || &data[..8] != SIGNATURE || &data[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(data[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(data[20..24].try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

fn is_png(data: &[u8]) -> bool {
    data.starts_with(b"\x89PNG\r\n\x1a\n")
}

fn is_iterm2_decodable(data: &[u8]) -> bool {
    is_png(data)
        || data.starts_with(&[0xFF, 0xD8, 0xFF]) // JPEG
        || data.starts_with(b"GIF87a")
        || data.starts_with(b"GIF89a")
}

/// Fill in a missing dimension from the PNG aspect ratio, assuming a
/// terminal cell is about twice as tall as it is wide. Explicit
/// dimensions always win; results are clamped to sane cell counts.
fn resolve_size(
    cols: Option<usize>,
    rows: Option<usize>,
    pixels: Option<(u32, u32)>,
) -> (usize, usize) {
    let cols = cols.map(|c| c.clamp(1, MAX_COLS));
    let rows = rows.map(|r| r.clamp(1, MAX_ROWS));
    let (cols, rows) = match (cols, rows, pixels) {
        (Some(c), Some(r), _) => (c, r),
        (Some(c), None, Some((w, h))) => {
            // rows = cols * (h/w) / 2 (cell aspect), rounded.
            let r = (c as u64 * u64::from(h) * 2 + u64::from(w)) / (u64::from(w) * 4);
            (c, usize::try_from(r).unwrap_or(1))
        }
        (None, Some(r), Some((w, h))) => {
            let c = (r as u64 * u64::from(w) * 4 + u64::from(h)) / (u64::from(h) * 2);
            (usize::try_from(c).unwrap_or(1), r)
        }
        (Some(c), None, None) => (c, c / 2),
        (None, Some(r), None) => (r * 2, r),
        (None, None, Some(_)) => {
            let (c, r) = resolve_size(Some(DEFAULT_COLS), None, pixels);
            (c, r)
        }
        (None, None, None) => (DEFAULT_COLS, DEFAULT_COLS / 2),
    };
    (cols.clamp(1, MAX_COLS), rows.clamp(1, MAX_ROWS))
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Append the base64 encoding of `data` to `out`. Padding is emitted
/// for a trailing partial 3-byte group, so callers encoding a stream
/// in pieces must split on 3-byte boundaries (kitty chunks do: 3072).
fn base64_encode_into(data: &[u8], out: &mut String) {
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(BASE64[(n >> 18) as usize & 63] as char);
        out.push(BASE64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            BASE64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            BASE64[n as usize & 63] as char
        } else {
            '='
        });
    }
}

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    base64_encode_into(data, &mut out);
    out
}

/// kitty graphics protocol, direct PNG transmission.
/// `a=T` transmit+display, `f=100` PNG, `t=d` direct, `c`/`r` cell
/// size, `C=1` do not move the cursor, `q=2` suppress the terminal's
/// OK/error reply (it would otherwise land in the shell prompt).
/// Payload is base64 in chunks of at most 4096 chars, `m=1` on all
/// but the last chunk.
pub fn kitty_escape(png: &[u8], cols: usize, rows: usize) -> String {
    use std::fmt::Write as _;
    // Encode straight into the output buffer, 3072 input bytes at a
    // time: that is exactly 4096 base64 chars with no padding (3072 is
    // a multiple of 3), so only the final chunk can carry padding and
    // the output is byte-identical to chunking a full base64 string,
    // without allocating or copying that string.
    let payload_len = png.len().div_ceil(3) * 4;
    let mut out = String::with_capacity(payload_len + payload_len / 4096 * 16 + 48);
    let mut chunks = png.chunks(3072).peekable();
    let mut first = true;
    while let Some(chunk) = chunks.next() {
        let more = u8::from(chunks.peek().is_some());
        if first {
            let _ = write!(
                out,
                "\x1b_Ga=T,f=100,t=d,c={cols},r={rows},C=1,q=2,m={more};"
            );
            first = false;
        } else {
            let _ = write!(out, "\x1b_Gm={more};");
        }
        base64_encode_into(chunk, &mut out);
        out.push_str("\x1b\\");
    }
    if first {
        // Empty payload: still emit one well-formed sequence.
        let _ = write!(
            out,
            "\x1b_Ga=T,f=100,t=d,c={cols},r={rows},C=1,q=2,m=0;\x1b\\"
        );
    }
    out
}

/// iTerm2 inline image: OSC 1337. `width`/`height` are in cells;
/// `preserveAspectRatio=1` keeps the image unstretched inside the
/// rectangle. iTerm2 leaves the cursor below the image, so move back
/// up to the origin row and column 0 to normalize with kitty.
pub fn iterm2_escape(data: &[u8], cols: usize, rows: usize) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(data.len() * 4 / 3 + 96);
    let _ = write!(
        out,
        "\x1b]1337;File=inline=1;width={cols};height={rows};preserveAspectRatio=1:"
    );
    out.push_str(&base64_encode(data));
    out.push('\x07');
    if rows > 1 {
        let _ = write!(out, "\x1b[{}A", rows - 1);
    }
    out.push('\r');
    out
}

/// Wrap an escape sequence in tmux DCS passthrough (`ESC` doubled),
/// for explicit-protocol use inside tmux with `allow-passthrough on`.
fn wrap_tmux(escape: &str) -> String {
    let mut out = String::with_capacity(escape.len() + 16);
    out.push_str("\x1bPtmux;");
    for ch in escape.chars() {
        if ch == '\x1b' {
            out.push('\x1b');
        }
        out.push(ch);
    }
    out.push_str("\x1b\\");
    out
}

/// Prepare an image logo, or decide to fall back to ASCII.
///
/// `tty` and `no_color` are passed in (rather than probed here) so
/// the caller controls when syscalls happen and tests stay pure.
/// Returns `Ok(None)` for intentional suppression, `Err(..)` for a
/// requested image that cannot be shown (caller warns, then falls
/// back to the ASCII logo).
pub fn prepare(
    path: &Path,
    cols: Option<usize>,
    rows: Option<usize>,
    choice: ProtocolChoice,
    tty: bool,
    no_color: bool,
) -> Result<Option<ImageLogo>, ImageError> {
    prepare_with_env(path, cols, rows, choice, tty, no_color, env_get)
}

fn prepare_with_env(
    path: &Path,
    cols: Option<usize>,
    rows: Option<usize>,
    choice: ProtocolChoice,
    tty: bool,
    no_color: bool,
    get: impl Fn(&str) -> Option<String>,
) -> Result<Option<ImageLogo>, ImageError> {
    // Never emit image escapes into a pipe, a file, JSON/export
    // (the caller does not even call us there) or a NO_COLOR run.
    if !tty || no_color || choice == ProtocolChoice::None {
        return Ok(None);
    }
    let in_tmux = get("TMUX").is_some_and(|v| !v.is_empty());
    let Some(protocol) = resolve(choice, &get) else {
        return Err(ImageError::UnsupportedTerminal);
    };
    let path = expand_home(path);
    // Size check before reading so a huge file is never slurped.
    match std::fs::metadata(&path) {
        Ok(meta) if meta.len() > MAX_IMAGE_BYTES => {
            return Err(ImageError::TooLarge(path));
        }
        Ok(_) => {}
        Err(err) => return Err(ImageError::Unreadable(path, err)),
    }
    let data = std::fs::read(&path).map_err(|err| ImageError::Unreadable(path.clone(), err))?;
    let decodable = match protocol {
        Protocol::Kitty => is_png(&data),
        Protocol::Iterm2 => is_iterm2_decodable(&data),
    };
    if !decodable {
        return Err(ImageError::UnsupportedFormat(path, protocol));
    }
    let (cols, rows) = resolve_size(cols, rows, png_dimensions(&data));
    let escape = match protocol {
        Protocol::Kitty => kitty_escape(&data, cols, rows),
        Protocol::Iterm2 => iterm2_escape(&data, cols, rows),
    };
    // Auto-detection declines inside tmux, so this only wraps an
    // explicitly chosen protocol.
    let escape = if in_tmux { wrap_tmux(&escape) } else { escape };
    Ok(Some(ImageLogo { escape, cols, rows }))
}

/// Is stdout a terminal? Only called when an image was requested.
pub fn stdout_is_tty() -> bool {
    unsafe { libc::isatty(1) == 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A real 1x1 transparent PNG.
    const PNG_1X1: &[u8] = include_bytes!("../../tests/fixtures/pixel.png");

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    #[test]
    fn base64_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(PNG_1X1), {
            // Cross-checked against the well-known 1x1 PNG encoding.
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8Xw8AAwMCAO+ip1sAAAAASUVORK5CYII="
        });
    }

    #[test]
    fn kitty_escape_bytes() {
        let esc = kitty_escape(PNG_1X1, 32, 16);
        assert!(
            esc.starts_with("\x1b_Ga=T,f=100,t=d,c=32,r=16,C=1,q=2,m=0;"),
            "{esc:?}"
        );
        assert!(esc.ends_with("\x1b\\"), "{esc:?}");
        assert!(esc.contains(&base64_encode(PNG_1X1)));
        assert_eq!(esc.matches("\x1b_G").count(), 1);
    }

    #[test]
    fn kitty_escape_chunks_at_4096() {
        // 6000 bytes -> 8000 base64 chars -> chunks of 4096 + 3904.
        let data = vec![0xABu8; 6000];
        let esc = kitty_escape(&data, 10, 5);
        let parts: Vec<&str> = esc.split("\x1b\\").filter(|p| !p.is_empty()).collect();
        assert_eq!(parts.len(), 2, "{esc:.80}");
        assert!(parts[0].starts_with("\x1b_Ga=T,f=100,t=d,c=10,r=5,C=1,q=2,m=1;"));
        assert_eq!(parts[0].split(';').nth(1).unwrap().len(), 4096);
        assert!(parts[1].starts_with("\x1b_Gm=0;"));
        assert_eq!(parts[1].split(';').nth(1).unwrap().len(), 8000 - 4096);
    }

    /// The pre-optimization kitty_escape: full base64 string first,
    /// then copied out in 4096-char chunks. Kept as the reference the
    /// direct-encoding implementation must match byte for byte.
    fn kitty_escape_reference(png: &[u8], cols: usize, rows: usize) -> String {
        use std::fmt::Write as _;
        let payload = base64_encode(png);
        let mut out = String::with_capacity(payload.len() + payload.len() / 4096 * 16 + 48);
        let mut chunks = payload.as_bytes().chunks(4096).peekable();
        let mut first = true;
        while let Some(chunk) = chunks.next() {
            let more = u8::from(chunks.peek().is_some());
            if first {
                let _ = write!(
                    out,
                    "\x1b_Ga=T,f=100,t=d,c={cols},r={rows},C=1,q=2,m={more};"
                );
                first = false;
            } else {
                let _ = write!(out, "\x1b_Gm={more};");
            }
            out.push_str(std::str::from_utf8(chunk).expect("base64 is ASCII"));
            out.push_str("\x1b\\");
        }
        if first {
            let _ = write!(
                out,
                "\x1b_Ga=T,f=100,t=d,c={cols},r={rows},C=1,q=2,m=0;\x1b\\"
            );
        }
        out
    }

    #[test]
    fn kitty_escape_matches_full_base64_reference() {
        // Empty, padding remainders, and both sides of the 3072-byte
        // (4096-char) chunk boundary, incl. an exact two-chunk payload.
        for len in [0, 1, 2, 3, 3071, 3072, 3073, 6144, 6000] {
            // Varied bytes, not a constant fill, so any reordering or
            // off-by-one in the direct encoder shows up.
            let data: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            assert_eq!(
                kitty_escape(&data, 10, 5),
                kitty_escape_reference(&data, 10, 5),
                "len {len}"
            );
        }
    }

    #[test]
    fn iterm2_escape_bytes() {
        let esc = iterm2_escape(PNG_1X1, 32, 16);
        assert!(
            esc.starts_with("\x1b]1337;File=inline=1;width=32;height=16;preserveAspectRatio=1:"),
            "{esc:?}"
        );
        assert!(esc.contains(&base64_encode(PNG_1X1)));
        // BEL terminator, cursor normalized back to the origin row.
        assert!(esc.ends_with("\x07\x1b[15A\r"), "{esc:?}");
        let one_row = iterm2_escape(PNG_1X1, 32, 1);
        assert!(one_row.ends_with("\x07\r"), "{one_row:?}");
    }

    #[test]
    fn detect_from_env() {
        assert_eq!(
            detect_protocol(env(&[("KITTY_WINDOW_ID", "1")])),
            Some(Protocol::Kitty)
        );
        assert_eq!(
            detect_protocol(env(&[("TERM", "xterm-kitty")])),
            Some(Protocol::Kitty)
        );
        assert_eq!(
            detect_protocol(env(&[("GHOSTTY_RESOURCES_DIR", "/usr/share/ghostty")])),
            Some(Protocol::Kitty)
        );
        assert_eq!(
            detect_protocol(env(&[("TERM", "xterm-ghostty")])),
            Some(Protocol::Kitty)
        );
        assert_eq!(
            detect_protocol(env(&[("TERM_PROGRAM", "WezTerm")])),
            Some(Protocol::Kitty)
        );
        assert_eq!(
            detect_protocol(env(&[("TERM_PROGRAM", "iTerm.app")])),
            Some(Protocol::Iterm2)
        );
        assert_eq!(
            detect_protocol(env(&[("LC_TERMINAL", "iTerm2")])),
            Some(Protocol::Iterm2)
        );
        // Plain terminals and sixel-only terminals: ASCII fallback.
        assert_eq!(detect_protocol(env(&[("TERM", "xterm-256color")])), None);
        assert_eq!(detect_protocol(env(&[("TERM", "foot")])), None);
        assert_eq!(detect_protocol(env(&[])), None);
        // tmux hides the outer terminal: auto declines even in kitty.
        assert_eq!(
            detect_protocol(env(&[
                ("TMUX", "/tmp/tmux-1000/default,1,0"),
                ("KITTY_WINDOW_ID", "1")
            ])),
            None
        );
    }

    #[test]
    fn png_dimensions_and_sizing() {
        assert_eq!(png_dimensions(PNG_1X1), Some((1, 1)));
        assert_eq!(png_dimensions(b"not a png"), None);
        // Square image, default width: half as many rows (cell aspect).
        assert_eq!(resolve_size(None, None, Some((100, 100))), (32, 16));
        // Wide 4:1 image at 40 cols -> 5 rows.
        assert_eq!(resolve_size(Some(40), None, Some((400, 100))), (40, 5));
        // Tall image, rows given -> cols derived.
        assert_eq!(resolve_size(None, Some(20), Some((100, 400))), (10, 20));
        // Explicit both wins; unknown aspect uses 2:1 cells.
        assert_eq!(resolve_size(Some(10), Some(3), Some((100, 100))), (10, 3));
        assert_eq!(resolve_size(None, None, None), (32, 16));
        // Clamps.
        assert_eq!(
            resolve_size(Some(9999), Some(9999), None),
            (MAX_COLS, MAX_ROWS)
        );
        assert_eq!(resolve_size(Some(0), Some(0), None), (1, 1));
    }

    fn temp_png() -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("omnifetch-image-test-{}.png", std::process::id()));
        std::fs::write(&path, PNG_1X1).unwrap();
        path
    }

    #[test]
    fn prepare_fallbacks() {
        let png = temp_png();
        let kitty = env(&[("TERM", "xterm-kitty")]);
        // Non-tty (pipe/file) and NO_COLOR: silent ASCII fallback,
        // the file is not even consulted.
        assert!(
            prepare_with_env(&png, None, None, ProtocolChoice::Auto, false, false, &kitty)
                .unwrap()
                .is_none()
        );
        assert!(
            prepare_with_env(&png, None, None, ProtocolChoice::Auto, true, true, &kitty)
                .unwrap()
                .is_none()
        );
        assert!(
            prepare_with_env(&png, None, None, ProtocolChoice::None, true, false, &kitty)
                .unwrap()
                .is_none()
        );
        // Unsupported terminal: error (caller warns + ASCII).
        let plain = env(&[("TERM", "xterm-256color")]);
        assert!(matches!(
            prepare_with_env(&png, None, None, ProtocolChoice::Auto, true, false, &plain),
            Err(ImageError::UnsupportedTerminal)
        ));
        // Missing file.
        assert!(matches!(
            prepare_with_env(
                Path::new("/nonexistent/omnifetch-logo.png"),
                None,
                None,
                ProtocolChoice::Auto,
                true,
                false,
                &kitty
            ),
            Err(ImageError::Unreadable(..))
        ));
        // Happy path, auto-detected kitty.
        let logo = prepare_with_env(&png, None, None, ProtocolChoice::Auto, true, false, &kitty)
            .unwrap()
            .expect("image");
        assert_eq!((logo.cols, logo.rows), (32, 16));
        assert!(logo.escape.starts_with("\x1b_G"));
        // Explicit protocol overrides detection (and tmux wrapping).
        let tmux = env(&[("TMUX", "/tmp/tmux,1,0"), ("TERM", "tmux-256color")]);
        let logo = prepare_with_env(
            &png,
            Some(8),
            Some(4),
            ProtocolChoice::Kitty,
            true,
            false,
            &tmux,
        )
        .unwrap()
        .expect("image");
        assert!(
            logo.escape.starts_with("\x1bPtmux;\x1b\x1b_G"),
            "{:?}",
            logo.escape
        );
        assert!(logo.escape.ends_with("\x1b\\"));
        std::fs::remove_file(&png).ok();
    }

    #[test]
    fn prepare_rejects_non_png_for_kitty() {
        let path =
            std::env::temp_dir().join(format!("omnifetch-image-test-{}.jpg", std::process::id()));
        std::fs::write(&path, [0xFF, 0xD8, 0xFF, 0xE0, 0, 0]).unwrap();
        let kitty = env(&[("TERM", "xterm-kitty")]);
        assert!(matches!(
            prepare_with_env(&path, None, None, ProtocolChoice::Auto, true, false, &kitty),
            Err(ImageError::UnsupportedFormat(_, Protocol::Kitty))
        ));
        // The same JPEG is fine for iTerm2, which decodes it itself.
        let logo = prepare_with_env(
            &path,
            None,
            None,
            ProtocolChoice::Iterm2,
            true,
            false,
            &kitty,
        )
        .unwrap()
        .expect("image");
        assert!(logo.escape.starts_with("\x1b]1337;"));
        std::fs::remove_file(&path).ok();
    }
}
