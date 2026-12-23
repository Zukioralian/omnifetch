use std::collections::HashMap;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

fn sorted_files(dir: &Path) -> Vec<fs::DirEntry> {
    let mut entries: Vec<fs::DirEntry> = match fs::read_dir(dir) {
        Ok(iter) => iter.flatten().collect(),
        Err(_) => Vec::new(),
    };
    entries.sort_by_key(|e| e.file_name());
    entries
}

/// Visible width of one logo line: character count with `$<digit>` colour
/// placeholders removed (they render as ANSI sequences, not glyphs). Must
/// stay in sync with `visible_width` in `src/ui/logos.rs`.
fn visible_width(line: &str) -> usize {
    let bytes = line.as_bytes();
    let mut width = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
            i += 2;
            continue;
        }
        // Count one character: skip UTF-8 continuation bytes.
        if bytes[i] & 0xC0 != 0x80 {
            width += 1;
        }
        i += 1;
    }
    width
}

/// `(line_count, max_visible_width, has_dollar)` for the lines that survive
/// the runtime parse: `str::lines`, `\r` trimmed, trailing blank lines
/// dropped. Precomputing this lets the renderer lay out a side logo in one
/// pass without scanning the art first.
fn logo_meta(content: &str) -> (usize, usize, bool) {
    let mut line_count = 0usize;
    let mut max_width = 0usize;
    let mut has_dollar = false;
    // Width/dollar state up to the last non-blank line; trailing blank
    // lines are dropped, so their (space) width must not count.
    let mut pending_width = 0usize;
    let mut pending_dollar = false;
    for (i, raw) in content.lines().enumerate() {
        let line = raw.trim_end_matches('\r');
        pending_width = pending_width.max(visible_width(line));
        pending_dollar |= line.contains('$');
        if !line.trim().is_empty() {
            line_count = i + 1;
            max_width = pending_width;
            has_dollar = pending_dollar;
        }
    }
    (line_count, max_width, has_dollar)
}

fn main() {
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=build.rs");

    let out_dir = env::var("OUT_DIR").expect("OUT_DIR not set");
    let mut entries: Vec<(u8, String, String)> = Vec::new();

    for (kind_id, kind) in [(0u8, "normal"), (1u8, "mini")] {
        let root = Path::new("assets").join(kind);
        for letter in sorted_files(&root) {
            if !letter.path().is_dir() {
                continue;
            }
            for file in sorted_files(&letter.path()) {
                let path = file.path();
                if path.extension().map(|e| e != "txt").unwrap_or(true) {
                    continue;
                }
                let stem = match path.file_stem() {
                    Some(s) => s.to_string_lossy().to_string(),
                    None => continue,
                };
                let content = fs::read_to_string(&path).expect("failed to read logo file");
                entries.push((kind_id, stem, content));
            }
        }
    }

    entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    // Stems live in their own blob so the binary search / fuzzy scan only
    // pages in stem bytes, never the (much larger) art. Identical art
    // (aliases such as `js`/`javascript`) is stored once in the content
    // blob; index rows for aliases point at the same range.
    let mut stems = String::new();
    let mut blob = String::new();
    let mut seen: HashMap<&str, (u32, u16)> = HashMap::new();
    // Packed index row (12 bytes):
    // (content_off, content_len, stem_off, stem_len, line_count,
    //  max_visible_width, flags) with flags bit0 = mini, bit1 = has_dollar.
    let mut index =
        String::from("pub static LOGO_INDEX: &[(u32, u16, u16, u8, u8, u8, u8)] = &[\n");
    for (kind_id, stem, content) in &entries {
        let stem_off = u16::try_from(stems.len()).expect("logo stems blob exceeds u16 offsets");
        let stem_len = u8::try_from(stem.len()).expect("logo stem exceeds u8 length");
        stems.push_str(stem);

        let (content_off, content_len) = match seen.get(content.as_str()) {
            Some(&range) => range,
            None => {
                let off = u32::try_from(blob.len()).expect("logo blob exceeds u32 offsets");
                let len = u16::try_from(content.len()).expect("single logo exceeds u16 length");
                blob.push_str(content);
                seen.insert(content.as_str(), (off, len));
                (off, len)
            }
        };

        let (line_count, max_width, has_dollar) = logo_meta(content);
        let line_count = u8::try_from(line_count).expect("logo exceeds u8 line count");
        let max_width = u8::try_from(max_width).expect("logo exceeds u8 visible width");
        let flags = kind_id | if has_dollar { 2 } else { 0 };
        writeln!(
            index,
            "    ({}, {}, {}, {}, {}, {}, {}),",
            content_off, content_len, stem_off, stem_len, line_count, max_width, flags
        )
        .expect("failed to write logo index");
    }
    index.push_str("];\n");

    fs::write(Path::new(&out_dir).join("logos_blob.txt"), &blob)
        .expect("failed to write logo blob");
    fs::write(Path::new(&out_dir).join("logos_stems.txt"), &stems)
        .expect("failed to write logo stems");

    let mut code = String::from(
        "pub static LOGO_BLOB: &str = include_str!(concat!(env!(\"OUT_DIR\"), \"/logos_blob.txt\"));\n\
         pub static LOGO_STEMS: &str = include_str!(concat!(env!(\"OUT_DIR\"), \"/logos_stems.txt\"));\n",
    );
    code.push_str(&index);
    fs::write(Path::new(&out_dir).join("logos_generated.rs"), code)
        .expect("failed to write generated logo table");
}
