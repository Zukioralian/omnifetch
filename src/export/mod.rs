//! SVG and HTML export of omnifetch terminal output.
//!
//! The renderer hands over one rendered buffer; export walks its lines as
//! `&str` slices and, per line, strips ANSI escapes and HTML-escapes in a
//! single fused pass — no `Vec<String>` of lines, no intermediate cleaned
//! string per line.

/// Appends `line` to `out` with ANSI escape sequences removed and
/// `&<>"` HTML-escaped, in one pass over the bytes.
fn push_stripped_escaped(out: &mut String, line: &str) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut start = 0usize; // start of the pending verbatim segment

    while i < len {
        // Skip 16 bytes at a time while none of them needs handling.
        #[cfg(target_arch = "x86_64")]
        if i + 16 <= len {
            let mask = unsafe {
                use std::arch::x86_64::*;
                let chunk = _mm_loadu_si128(bytes.as_ptr().add(i) as *const __m128i);
                let mut hits = _mm_cmpeq_epi8(chunk, _mm_set1_epi8(0x1B));
                hits = _mm_or_si128(hits, _mm_cmpeq_epi8(chunk, _mm_set1_epi8(b'&' as i8)));
                hits = _mm_or_si128(hits, _mm_cmpeq_epi8(chunk, _mm_set1_epi8(b'<' as i8)));
                hits = _mm_or_si128(hits, _mm_cmpeq_epi8(chunk, _mm_set1_epi8(b'>' as i8)));
                hits = _mm_or_si128(hits, _mm_cmpeq_epi8(chunk, _mm_set1_epi8(b'"' as i8)));
                _mm_movemask_epi8(hits) as u32
            };
            if mask == 0 {
                i += 16;
                continue;
            }
            i += mask.trailing_zeros() as usize;
        }

        match bytes[i] {
            0x1B => {
                out.push_str(&line[start..i]);
                i = crate::utils::skip_ansi(bytes, i);
                start = i;
            }
            b'&' | b'<' | b'>' | b'"' => {
                out.push_str(&line[start..i]);
                out.push_str(match bytes[i] {
                    b'&' => "&amp;",
                    b'<' => "&lt;",
                    b'>' => "&gt;",
                    _ => "&quot;",
                });
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    out.push_str(&line[start..]);
}

pub fn export_html(rendered: &str) -> String {
    let mut html = String::with_capacity(rendered.len() + 256);
    html.push_str("<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n");
    html.push_str("<title>omnifetch</title>\n");
    html.push_str("<style>\n");
    html.push_str(
        "body { background: #1e1e2e; color: #cdd6f4; font-family: monospace; padding: 2rem; }\n",
    );
    html.push_str("pre { line-height: 1.4; }\n");
    html.push_str("</style>\n</head>\n<body>\n<pre>\n");

    for line in rendered.lines() {
        push_stripped_escaped(&mut html, line);
        html.push('\n');
    }

    html.push_str("</pre>\n</body>\n</html>\n");
    html
}

pub fn export_svg(rendered: &str) -> String {
    let width = 700;
    let height = (rendered.lines().count() * 20) + 40;
    let mut svg = String::with_capacity(rendered.len() + 512);
    use std::fmt::Write;
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\">",
        width, height
    );
    svg.push_str("<rect width=\"100%\" height=\"100%\" fill=\"#181825\" rx=\"10\"/>\n");
    svg.push_str("<style>\n.txt { font-family: 'JetBrains Mono', 'Fira Code', monospace; font-size: 14px; fill: #cdd6f4; white-space: pre; }\n</style>\n");

    let mut y = 30;
    for line in rendered.lines() {
        let _ = write!(svg, "<text x=\"20\" y=\"{}\" class=\"txt\">", y);
        push_stripped_escaped(&mut svg, line);
        svg.push_str("</text>\n");
        y += 20;
    }

    svg.push_str("</svg>\n");
    svg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fused_strip_and_escape() {
        let mut out = String::new();
        push_stripped_escaped(&mut out, "\x1b[31m<a> & \"b\"\x1b[0m");
        assert_eq!(out, "&lt;a&gt; &amp; &quot;b&quot;");
        // OSC terminated by ST: the byte after ST is kept.
        let mut out = String::new();
        push_stripped_escaped(&mut out, "\x1b]8;;http://x\x1b\\\x07link");
        assert_eq!(out, "\x07link");
        // ESC before a multibyte character is not a two-byte escape:
        // the character must survive intact (and not panic on a
        // non-char-boundary slice).
        let mut out = String::new();
        push_stripped_escaped(&mut out, "a\x1bé<");
        assert_eq!(out, "aé&lt;");
        // OSC terminated by BEL, CSI, and a long plain run (SSE path).
        let mut out = String::new();
        push_stripped_escaped(
            &mut out,
            "0123456789abcdef\x1b]0;title\x07ghij\x1b[1;36mklmnop",
        );
        assert_eq!(out, "0123456789abcdefghijklmnop");
    }

    #[test]
    fn export_shapes() {
        let html = export_html("a<b\n\x1b[31mc\x1b[0m\n");
        assert!(html.contains("<pre>\na&lt;b\nc\n</pre>"), "{html}");
        let svg = export_svg("one\ntwo\n");
        assert!(svg.contains("height=\"80\""), "{svg}");
        assert!(
            svg.contains("y=\"30\"") && svg.contains("y=\"50\""),
            "{svg}"
        );
    }
}
