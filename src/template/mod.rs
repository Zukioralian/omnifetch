//! Template engine supporting filters, pipelines, arithmetic, random ranges and progress bars.
//! Compliant with FUNCTIONS.md specification.

use std::borrow::Cow;
use std::collections::HashMap;

mod validate;

/// Hard cap for user-controlled widths so a malformed config cannot request a
/// multi-gigabyte `String::repeat` and abort the process.
const MAX_RENDER_WIDTH: usize = 4096;

/// Hard cap for one `replace` stage's result. Chained replaces with an
/// empty or short pattern and a longer replacement grow the value
/// exponentially (found by fuzzing: seven stages already took ~0.7 s,
/// a few more hang/OOM), so a stage whose result would exceed this is
/// skipped, like the width caps above.
const MAX_REPLACE_RESULT: usize = 64 * 1024;

/// Deepest conditional nesting (`{?var}…{?}`) the renderer and the
/// checker accept. Beyond it the template is malformed: the checker
/// reports it and the renderer falls back to the legacy literal
/// rendering, so a pathological config cannot grow an unbounded stack.
pub(crate) const MAX_CONDITIONAL_DEPTH: usize = 64;

/// One conditional marker inside a template: `{?var}` / `{/var}` open
/// a block, `{?}` / `{/}` close the innermost open block of the same
/// kind. The syntax is exact — no spaces inside the braces — so the
/// renderer can spot candidates with a plain substring search and
/// templates without markers keep the original fast path untouched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Conditional<'a> {
    Open { negative: bool, var: &'a str },
    Close { negative: bool },
}

/// Classify a raw (untrimmed) expression as a conditional marker.
/// `None` means an ordinary expression. `Some(Err(()))` means it
/// starts like a marker (`?` or `/`) but the variable name is not a
/// plain `[A-Za-z0-9_]+` name: malformed for the checker, and the
/// renderer treats the whole template as legacy text (see
/// [`TemplateEngine::render`]).
/// One `find_byte` pass looking for a `{?` / `{/` candidate, so a
/// template without conditionals pays a single extra scan (the same
/// byte search the renderer itself starts with) and nothing else.
fn has_conditional_marker(template: &str) -> bool {
    let bytes = template.as_bytes();
    let mut rest = bytes;
    while let Some(i) = crate::utils::find_byte(rest, b'{') {
        if matches!(rest.get(i + 1), Some(b'?' | b'/')) {
            return true;
        }
        rest = &rest[i + 1..];
    }
    false
}

pub(crate) fn conditional_token(expr: &str) -> Option<Result<Conditional<'_>, ()>> {
    let (negative, rest) = match expr.as_bytes().first() {
        Some(b'?') => (false, &expr[1..]),
        Some(b'/') => (true, &expr[1..]),
        _ => return None,
    };
    if rest.is_empty() {
        return Some(Ok(Conditional::Close { negative }));
    }
    // Variable names may start with a digit (`{?1m}` for loadavg).
    if rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        Some(Ok(Conditional::Open {
            negative,
            var: rest,
        }))
    } else {
        Some(Err(()))
    }
}

pub(crate) fn validate(template: &str) -> Result<(), String> {
    validate::template(template)
}

/// Variable names a template reads, for `--check-config` warnings about
/// names a module never supplies. Built-ins (colors, bars, env/date) and
/// literals are not variables.
pub(crate) fn template_variables(template: &str) -> Vec<String> {
    validate::variables(template)
}

#[derive(Default)]
struct Syntax {
    quote: Option<u8>,
    previous: u8,
    parens: usize,
}

impl Syntax {
    fn at_top(&self) -> bool {
        self.quote.is_none() && self.parens == 0
    }

    // Return false for an unmatched close. The renderer remains permissive;
    // the config checker uses this to report a syntax error.
    fn advance(&mut self, byte: u8) -> bool {
        let previous = std::mem::replace(&mut self.previous, byte);
        if let Some(quote) = self.quote {
            if byte == quote {
                self.quote = None;
            }
        } else {
            // Only start quotes at token boundaries; apostrophes inside
            // unquoted literals such as `Sam's system` are ordinary text.
            match byte {
                b'\'' | b'"'
                    if previous.is_ascii_whitespace()
                        || matches!(previous, 0 | b'(' | b',' | b':' | b'|') =>
                {
                    self.quote = Some(byte);
                }
                b'(' => self.parens += 1,
                b')' if self.parens == 0 => return false,
                b')' => self.parens -= 1,
                _ => {}
            }
        }
        true
    }
}

// `expr` begins immediately after the opening brace.
fn expression_end(expr: &str, strict: bool) -> Result<usize, &'static str> {
    let mut syntax = Syntax::default();
    let mut nested = 0;
    for (i, byte) in expr.bytes().enumerate() {
        if syntax.quote.is_none() {
            match byte {
                b'{' if strict => return Err("nested braces in expression"),
                b'}' if strict && syntax.parens != 0 => {
                    return Err("missing closing ')' in expression");
                }
                b'{' => nested += 1,
                b'}' if nested == 0 => return Ok(i),
                b'}' => nested -= 1,
                _ => {}
            }
        }
        if !syntax.advance(byte) && strict {
            return Err("unexpected ')' in expression");
        }
    }
    Err(if syntax.quote.is_some() {
        "unterminated quoted text"
    } else {
        "missing closing '}'"
    })
}

fn literal_parameter(s: &str) -> &str {
    s.trim().trim_matches('\'').trim_matches('"')
}

fn pipeline_separator(expr: &str) -> Option<u8> {
    let mut syntax = Syntax::default();
    let mut colon = None;
    for byte in expr.bytes() {
        if syntax.at_top() {
            match byte {
                b'|' => return Some(byte),
                b':' => colon = Some(byte),
                _ => {}
            }
        }
        syntax.advance(byte);
    }
    colon
}

fn split_top_level_once(s: &str, separator: u8) -> Option<(&str, &str)> {
    let mut syntax = Syntax::default();
    for (i, byte) in s.bytes().enumerate() {
        if byte == separator && syntax.at_top() {
            return Some((&s[..i], &s[i + 1..]));
        }
        syntax.advance(byte);
    }
    None
}

fn split_top_level(s: &str, separator: u8) -> impl Iterator<Item = &str> {
    let mut rest = Some(s);
    std::iter::from_fn(move || {
        let s = rest.take()?;
        if let Some((segment, tail)) = split_top_level_once(s, separator) {
            rest = Some(tail);
            Some(segment.trim())
        } else {
            Some(s.trim())
        }
    })
}

fn call_head(expr: &str) -> Option<(&str, &str)> {
    if expr.starts_with(['\'', '"']) {
        return None;
    }
    let (name, rest) = expr.split_once('(')?;
    let name = name.trim_end();
    (!name.is_empty() && !name.contains(char::is_whitespace)).then_some((name, rest))
}

fn arithmetic_operator(expr: &str) -> Option<usize> {
    expr.bytes()
        .enumerate()
        .skip(1)
        .find_map(|(i, byte)| matches!(byte, b'+' | b'-' | b'*' | b'/').then_some(i))
}

fn size_number(s: &str) -> Option<f64> {
    if !s.contains(',') {
        return s.parse().ok();
    }
    // Strip thousands separators into a stack buffer instead of allocating.
    if s.len() <= 64 {
        let mut buf = [0u8; 64];
        let mut n = 0;
        for &b in s.as_bytes() {
            if b != b',' {
                buf[n] = b;
                n += 1;
            }
        }
        std::str::from_utf8(&buf[..n]).ok()?.parse().ok()
    } else {
        s.replace(',', "").parse().ok()
    }
}

#[derive(Clone, Copy)]
enum Filter {
    Upper,
    Lower,
    Title,
    Trim,
    Truncate,
    Remove,
    Replace,
    Default,
    PadLeft,
    PadRight,
    Round,
    Bar,
    BarColor,
    Gib,
    Mib,
    Kib,
    // `gb`/`mb`/`kb` follow `[units] binary_prefix`: aliases of the
    // binary filters under iec (historical), decimal under si.
    Gb,
    Mb,
    Kb,
    Raw,
    Human,
}

impl Filter {
    fn named(name: &str) -> Option<Self> {
        // Exact match first. Note the deliberate asymmetry, preserved from
        // the original: `trunc`/`remove`/`replace`/`default`/`pad_*`/
        // `round` are case-sensitive, the rest are not.
        Some(match name {
            "trunc" | "truncate" => Self::Truncate,
            "remove" => Self::Remove,
            "replace" => Self::Replace,
            "default" => Self::Default,
            "pad_left" => Self::PadLeft,
            "pad_right" => Self::PadRight,
            "round" => Self::Round,
            "upper" | "uppercase" => Self::Upper,
            "lower" | "lowercase" => Self::Lower,
            "title" | "capitalize" => Self::Title,
            "trim" => Self::Trim,
            "bar" => Self::Bar,
            "bar_color" => Self::BarColor,
            "gib" => Self::Gib,
            "mib" => Self::Mib,
            "kib" => Self::Kib,
            "gb" => Self::Gb,
            "mb" => Self::Mb,
            "kb" => Self::Kb,
            "raw" | "bytes" | "b" => Self::Raw,
            "human" => Self::Human,
            _ => {
                // Case-insensitive aliases only, via a lowercased stack copy.
                let bytes = name.as_bytes();
                if bytes.len() > 10 {
                    return None;
                }
                let mut buf = [0u8; 10];
                for (dst, &b) in buf.iter_mut().zip(bytes) {
                    *dst = b.to_ascii_lowercase();
                }
                return match &buf[..bytes.len()] {
                    b"upper" | b"uppercase" => Some(Self::Upper),
                    b"lower" | b"lowercase" => Some(Self::Lower),
                    b"title" | b"capitalize" => Some(Self::Title),
                    b"trim" => Some(Self::Trim),
                    b"bar" => Some(Self::Bar),
                    b"bar_color" => Some(Self::BarColor),
                    b"gib" => Some(Self::Gib),
                    b"mib" => Some(Self::Mib),
                    b"kib" => Some(Self::Kib),
                    b"gb" => Some(Self::Gb),
                    b"mb" => Some(Self::Mb),
                    b"kb" => Some(Self::Kb),
                    b"raw" | b"bytes" | b"b" => Some(Self::Raw),
                    b"human" => Some(Self::Human),
                    _ => None,
                };
            }
        })
    }
}

pub struct TemplateEngine<'e> {
    pub bar_width: usize,
    pub bar_fill: Cow<'e, str>,
    pub bar_empty: Cow<'e, str>,
    /// `[bar] yellow_at` / `red_at` / `mono` (defaults 60/85/false
    /// reproduce the historical `bar_color` scheme).
    pub bar_yellow_at: usize,
    pub bar_red_at: usize,
    pub bar_mono: bool,
    /// `--privacy`: `{env(USER)}` and friends are masked even
    /// though template literals are user-authored text.
    pub privacy: bool,
}

impl Default for TemplateEngine<'_> {
    fn default() -> Self {
        Self {
            bar_width: 16,
            bar_fill: Cow::Borrowed("■"),
            bar_empty: Cow::Borrowed(" "),
            bar_yellow_at: 60,
            bar_red_at: 85,
            bar_mono: false,
            privacy: false,
        }
    }
}

impl<'e> TemplateEngine<'e> {
    pub fn new(bar_width: usize, bar_fill: &'e str, bar_empty: &'e str) -> Self {
        Self {
            bar_width,
            bar_fill: Cow::Borrowed(bar_fill),
            bar_empty: Cow::Borrowed(bar_empty),
            ..Self::default()
        }
    }

    pub fn with_bar_options(
        mut self,
        yellow_at: usize,
        red_at: usize,
        mono: bool,
        privacy: bool,
    ) -> Self {
        self.bar_yellow_at = yellow_at;
        self.bar_red_at = red_at;
        self.bar_mono = mono;
        self.privacy = privacy;
        self
    }

    /// Render template string given variables and raw metrics.
    ///
    /// Conditional blocks: `{?var}…{?}` renders its body only when
    /// `var` is present and non-empty, `{/var}…{/}` only when it is
    /// absent or empty. Blocks nest (mixed kinds included); the
    /// condition reads module variables only, so `{?red}` is false —
    /// built-ins are not variables. Expressions inside a suppressed
    /// block are not evaluated.
    ///
    /// A template whose markers do not balance (unclosed block,
    /// stray or mismatched close, bad variable name, nesting past
    /// [`MAX_CONDITIONAL_DEPTH`]) renders exactly as it did before
    /// conditionals existed — markers print as literal text — while
    /// `--check-config` reports the syntax error. That keeps old
    /// templates with a lone `{?` or a literal `{/path}` byte-stable
    /// at runtime instead of silently swallowing text.
    pub fn render(&self, template: &str, vars: &HashMap<String, String>) -> String {
        if has_conditional_marker(template)
            && let Some(rendered) = self.render_conditional(template, vars)
        {
            return rendered;
        }
        self.render_plain(template, vars)
    }

    /// The original renderer, unchanged: every `{...}` is an
    /// expression, everything else is literal text.
    fn render_plain(&self, template: &str, vars: &HashMap<String, String>) -> String {
        let bytes = template.as_bytes();
        let len = bytes.len();
        let mut result = String::with_capacity(len + 64);
        let mut last = 0;

        while let Some(rel) = crate::utils::find_byte(&bytes[last..], b'{') {
            let i = last + rel;
            result.push_str(&template[last..i]);
            let start = i + 1;
            let end = start + expression_end(&template[start..], false).unwrap_or(len - start);
            let expr = template[start..end].trim();
            result.push_str(&self.eval_expr(expr, vars));
            last = if end < len { end + 1 } else { end }; // skip '}'
        }
        if last < len {
            result.push_str(&template[last..len]);
        }
        result
    }

    /// Single-pass conditional rendering. Returns `None` for a
    /// malformed conditional structure; the caller then re-renders
    /// with the legacy path. Frames live in a fixed stack array, so
    /// a conditional template allocates nothing beyond the result.
    fn render_conditional(&self, template: &str, vars: &HashMap<String, String>) -> Option<String> {
        let bytes = template.as_bytes();
        let len = bytes.len();
        let mut result = String::with_capacity(len + 64);
        // (negative, condition holds) per open block; `inactive`
        // counts frames whose condition failed, so the current text
        // is emitted only when it is zero.
        let mut stack = [(false, true); MAX_CONDITIONAL_DEPTH];
        let mut depth = 0usize;
        let mut inactive = 0usize;
        let mut last = 0usize;

        while let Some(rel) = crate::utils::find_byte(&bytes[last..], b'{') {
            let i = last + rel;
            if inactive == 0 {
                result.push_str(&template[last..i]);
            }
            let start = i + 1;
            let end = start + expression_end(&template[start..], false).unwrap_or(len - start);
            let raw_expr = &template[start..end];
            match conditional_token(raw_expr) {
                Some(Ok(Conditional::Open { negative, var })) => {
                    if depth == MAX_CONDITIONAL_DEPTH {
                        return None;
                    }
                    let present = vars.get(var).is_some_and(|value| !value.is_empty());
                    let holds = present != negative;
                    stack[depth] = (negative, holds);
                    depth += 1;
                    if !holds {
                        inactive += 1;
                    }
                }
                Some(Ok(Conditional::Close { negative })) => {
                    if depth == 0 || stack[depth - 1].0 != negative {
                        return None;
                    }
                    depth -= 1;
                    if !stack[depth].1 {
                        inactive -= 1;
                    }
                }
                Some(Err(())) => return None,
                None => {
                    if inactive == 0 {
                        result.push_str(&self.eval_expr(raw_expr.trim(), vars));
                    }
                }
            }
            last = if end < len { end + 1 } else { end };
        }
        if depth != 0 {
            return None;
        }
        if last < len {
            result.push_str(&template[last..len]);
        }
        Some(result)
    }

    fn eval_expr<'a>(&self, expr: &'a str, vars: &'a HashMap<String, String>) -> Cow<'a, str> {
        // 1. Color codes and attributes
        match expr {
            "red" => return Cow::Borrowed("\x1b[31m"),
            "green" => return Cow::Borrowed("\x1b[32m"),
            "yellow" => return Cow::Borrowed("\x1b[33m"),
            "blue" => return Cow::Borrowed("\x1b[34m"),
            "magenta" => return Cow::Borrowed("\x1b[35m"),
            "cyan" => return Cow::Borrowed("\x1b[36m"),
            "white" => return Cow::Borrowed("\x1b[37m"),
            "black" => return Cow::Borrowed("\x1b[30m"),
            "bright_red" => return Cow::Borrowed("\x1b[91m"),
            "bright_green" => return Cow::Borrowed("\x1b[92m"),
            "bright_yellow" => return Cow::Borrowed("\x1b[93m"),
            "bright_blue" => return Cow::Borrowed("\x1b[94m"),
            "bright_magenta" => return Cow::Borrowed("\x1b[95m"),
            "bright_cyan" => return Cow::Borrowed("\x1b[96m"),
            "bright_white" => return Cow::Borrowed("\x1b[97m"),
            "gray" | "grey" => return Cow::Borrowed("\x1b[90m"),
            "bold" => return Cow::Borrowed("\x1b[1m"),
            "reset" => return Cow::Borrowed("\x1b[0m"),
            _ => {}
        }

        let Some(separator) = pipeline_separator(expr) else {
            // Bare `{bar}` / `{b}` / `{bar_color}` uses the module
            // percentage.
            return if matches!(expr, "bar" | "b" | "bar_color") {
                Cow::Owned(self.render_custom_bar(
                    Self::percent_of(vars),
                    std::iter::empty(),
                    expr == "bar_color",
                ))
            } else {
                self.eval_primary(expr, vars)
            };
        };
        let mut stages = split_top_level(expr, separator);
        let primary = stages.next().unwrap_or_default();

        // Colon bar syntax: {bar:15:=:-} or {bar_color:15}
        if matches!(primary, "bar" | "bar_color") {
            let pct = Self::percent_of(vars);
            return Cow::Owned(self.render_custom_bar(pct, stages, primary == "bar_color"));
        }

        let mut current_val = self.eval_primary(primary, vars);

        for stage in stages {
            let (name, args) = call_head(stage)
                .and_then(|(name, rest)| Some((name, Some(rest.strip_suffix(')')?))))
                .unwrap_or((stage, None));
            current_val = self.apply_filter(current_val, name, args, vars);
        }

        current_val
    }

    fn eval_primary<'a>(&self, expr: &'a str, vars: &'a HashMap<String, String>) -> Cow<'a, str> {
        if let Some((name, rest)) = call_head(expr)
            && let Some(inner) = rest.strip_suffix(')')
        {
            // These built-ins consume raw arguments rather than evaluating input.
            match name {
                "date" | "time" => {
                    return Cow::Owned(Self::format_date(literal_parameter(inner)));
                }
                "env" => {
                    let name = literal_parameter(inner);
                    let value = std::env::var(name).unwrap_or_default();
                    return Cow::Owned(if self.privacy {
                        match name {
                            "USER" | "LOGNAME" | "HOSTNAME" => crate::privacy::MASK.to_string(),
                            "HOME" => "~".to_string(),
                            _ => crate::privacy::scrub_text(&value),
                        }
                    } else {
                        value
                    });
                }
                "bar" | "bar_color" => {
                    let pct = Self::percent_of(vars);
                    return Cow::Owned(self.render_custom_bar(
                        pct,
                        split_top_level(inner, b','),
                        name == "bar_color",
                    ));
                }
                _ => {}
            }

            // Generic call form: upper(name), trunc(name, 20), gib(used)…
            let (first, extra) = match split_top_level_once(inner, b',') {
                Some((first, extra)) => (first, Some(extra)),
                None => (inner, None),
            };
            let base = self.eval_expr(first.trim(), vars);
            return self.apply_filter(base, name, extra, vars);
        }

        // Direct variable lookup or arithmetic
        if let Some(val) = vars.get(expr) {
            return Cow::Borrowed(val.as_str());
        }

        // Arithmetic evaluation: e.g. used + 2 GiB, used * 2, pct + 5%, used + 2..4 GiB
        if let Some(res) = self.eval_arithmetic(expr, vars) {
            return Cow::Owned(res);
        }

        // Standalone random range: e.g. {2..4 GiB} or {10..20}
        if let Some((low_s, high_unit)) = expr.split_once("..") {
            let low = low_s.trim().parse::<f64>().unwrap_or(0.0);
            let mut parts = high_unit.split_whitespace();
            if let Some(high) = parts.next().and_then(|h| h.parse::<f64>().ok()) {
                let unit = parts.next().unwrap_or("");
                let rand_val = Self::pseudo_random(low, high);
                return Cow::Owned(if unit.is_empty() {
                    format!("{:.1}", rand_val)
                } else {
                    format!("{:.2} {}", rand_val, unit)
                });
            }
        }

        // Literal fallback
        Cow::Borrowed(expr)
    }

    /// Applies one filter stage. Takes and returns `Cow` so no-op stages
    /// (`default` on a non-empty value, `truncate`/`pad_*` that change
    /// nothing, `remove`/`replace` whose pattern is absent, unknown
    /// filters, wrong argument shapes) pass the value through without
    /// allocating a copy.
    fn apply_filter<'a>(
        &self,
        val: Cow<'a, str>,
        name: &str,
        args: Option<&'a str>,
        vars: &HashMap<String, String>,
    ) -> Cow<'a, str> {
        use Filter::*;
        let Some(filter) = Filter::named(name) else {
            return val;
        };
        match (filter, args) {
            (Upper, None) => Cow::Owned(val.to_uppercase()),
            (Lower, None) => Cow::Owned(val.to_lowercase()),
            (Trim, None) => match val {
                Cow::Borrowed(s) => Cow::Borrowed(s.trim()),
                Cow::Owned(s) => {
                    if s.trim().len() == s.len() {
                        Cow::Owned(s)
                    } else {
                        Cow::Owned(s.trim().to_string())
                    }
                }
            },
            (Title, None) => {
                let mut title = String::with_capacity(val.len());
                for (index, word) in val.split_whitespace().enumerate() {
                    if index > 0 {
                        title.push(' ');
                    }
                    let mut chars = word.chars();
                    if let Some(first) = chars.next() {
                        title.extend(first.to_uppercase());
                        title.push_str(chars.as_str());
                    }
                }
                Cow::Owned(title)
            }
            (Remove, Some(pattern)) => {
                let pattern = literal_parameter(pattern);
                if pattern.is_empty() || !val.contains(pattern) {
                    val
                } else {
                    Cow::Owned(val.replace(pattern, ""))
                }
            }
            (Replace, Some(args)) => {
                let mut parts = split_top_level(args, b',');
                if let (Some(old), Some(new), None) = (parts.next(), parts.next(), parts.next()) {
                    let (old, new) = (literal_parameter(old), literal_parameter(new));
                    if !old.is_empty() && !val.contains(old) {
                        return val;
                    }
                    if old.is_empty() && new.is_empty() {
                        return val;
                    }
                    // Bound exponential growth from chained stages: an
                    // empty pattern matches between every char, a short
                    // one can match everywhere. Estimate the result
                    // size and skip the stage if it would explode.
                    if new.len() > old.len() {
                        let matches = if old.is_empty() {
                            val.chars().count() + 1
                        } else {
                            val.matches(old).count()
                        };
                        let growth = matches.saturating_mul(new.len() - old.len());
                        if val.len().saturating_add(growth) > MAX_REPLACE_RESULT {
                            return val;
                        }
                    }
                    return Cow::Owned(val.replace(old, new));
                }
                val
            }
            (Default, Some(fallback)) if val.is_empty() => {
                Cow::Borrowed(literal_parameter(fallback))
            }
            (Default, Some(_)) => val,
            (Truncate | PadLeft | PadRight | Round, Some(arg)) => {
                let Ok(width) = arg.trim().parse::<usize>() else {
                    return val;
                };
                match filter {
                    Truncate => {
                        if val.len() <= width {
                            return val; // char count <= byte count <= width
                        }
                        if width == 0 {
                            return Cow::Owned("…".to_string());
                        }
                        let mut cut = val.len();
                        for (n, (byte_idx, _ch)) in val.char_indices().enumerate() {
                            if n == width - 1 {
                                cut = byte_idx; // keep the first width-1 chars
                            } else if n == width {
                                // More than `width` chars: keep width-1 + '…'.
                                let mut truncated = String::with_capacity(cut + 3);
                                truncated.push_str(&val[..cut]);
                                truncated.push('…');
                                return Cow::Owned(truncated);
                            }
                        }
                        val
                    }
                    Round => match val.trim().parse::<f64>() {
                        Ok(num) => Cow::Owned(format!("{num:.width$}", width = width.min(64))),
                        Err(_) => val,
                    },
                    _ => {
                        let width = width.min(MAX_RENDER_WIDTH);
                        let len = val.chars().count();
                        if len >= width {
                            return val;
                        }
                        let pad = width - len;
                        let mut padded = String::with_capacity(val.len() + pad);
                        let push_pad = |out: &mut String| {
                            const SPACES: &str =
                                "                                                                ";
                            let mut n = pad;
                            while n > 0 {
                                let chunk = n.min(SPACES.len());
                                out.push_str(&SPACES[..chunk]);
                                n -= chunk;
                            }
                        };
                        if matches!(filter, PadLeft) {
                            push_pad(&mut padded);
                            padded.push_str(&val);
                        } else {
                            padded.push_str(&val);
                            push_pad(&mut padded);
                        }
                        Cow::Owned(padded)
                    }
                }
            }
            (Bar | BarColor, _) if args.is_none() || matches!(name, "bar" | "bar_color") => {
                let pct = Self::percent_of(vars);
                Cow::Owned(self.render_custom_bar(
                    pct,
                    args.into_iter().flat_map(|s| split_top_level(s, b',')),
                    matches!(filter, BarColor),
                ))
            }
            (Gib | Mib | Kib | Gb | Mb | Kb | Raw | Human, None) => {
                match Self::parse_size(&val) {
                    Some(bytes) => Cow::Owned(match filter {
                        Human => crate::utils::format_bytes(bytes.max(0.0) as u64),
                        Raw => (bytes.round().max(0.0) as u64).to_string(),
                        // gib/mib/kib are always binary; gb/mb/kb
                        // follow [units] binary_prefix.
                        Gib => Self::format_unit(bytes, 3, false, 2),
                        Mib => Self::format_unit(bytes, 2, false, 1),
                        Kib => Self::format_unit(bytes, 1, false, 0),
                        Gb => Self::format_unit(bytes, 3, crate::utils::size_units().si, 2),
                        Mb => Self::format_unit(bytes, 2, crate::utils::size_units().si, 1),
                        _ => Self::format_unit(bytes, 1, crate::utils::size_units().si, 0),
                    }),
                    None => val,
                }
            }
            _ => val,
        }
    }

    fn pseudo_random(min: f64, max: f64) -> f64 {
        let seed = crate::utils::rdtsc();
        let frac = ((seed % 10000) as f64) / 10000.0;
        min + (max - min) * frac
    }

    fn eval_arithmetic(&self, expr: &str, vars: &HashMap<String, String>) -> Option<String> {
        let i = arithmetic_operator(expr)?;
        let op = expr.as_bytes()[i] as char;
        let left = expr[..i].trim();
        let right = expr[i + 1..].trim();
        if left.is_empty() || right.is_empty() {
            return None;
        }

        let left_raw: &str = match vars.get(left) {
            Some(v) => v.as_str(),
            None => {
                // A literal on the left must be a number, optionally with a unit.
                Self::parse_size_parts(left)?;
                left
            }
        };

        let left_parts = Self::parse_size_parts(left_raw);
        let left_is_percent = left_raw.trim().ends_with('%');

        // Right side: random range, percentage, or a number with an optional unit.
        let right_value: f64;
        let mut right_unit_mult: f64 = 1.0;
        let mut right_has_unit = false;
        let right_is_percent;
        let mut is_random = false;

        if let Some((low_s, high_rest)) = right.split_once("..") {
            let low = low_s.trim().parse::<f64>().ok()?;
            let mut parts = high_rest.split_whitespace();
            let high = parts.next()?.parse::<f64>().ok()?;
            if let Some(unit) = parts.next() {
                right_unit_mult = Self::unit_multiplier(unit)?;
                right_has_unit = true;
            }
            right_value = Self::pseudo_random(low, high);
            is_random = true;
            right_is_percent = false;
        } else if let Some(p) = right.strip_suffix('%') {
            right_value = p.trim().parse::<f64>().ok()?;
            right_is_percent = true;
        } else {
            let (v, mult, had_unit) = Self::parse_size_parts(right)?;
            right_value = v;
            right_unit_mult = mult;
            right_has_unit = had_unit;
            right_is_percent = false;
        }

        // Percentage offset on a percentage value: plain numeric arithmetic.
        if right_is_percent
            && (left_is_percent || (left_parts.is_none() && !left_raw.contains(' ')))
        {
            // Reuse the already-parsed left value when it is a plain
            // number (a comma-grouped one re-parses, and fails, exactly
            // as before).
            let base = match left_parts {
                Some((v, _, false)) if !left_raw.contains(',') && left_raw.ends_with('%') => v,
                _ => left_raw.trim_end_matches('%').trim().parse::<f64>().ok()?,
            };
            let res = match op {
                '+' => base + right_value,
                '-' => base - right_value,
                '*' => base * right_value,
                _ => {
                    if right_value == 0.0 {
                        return None;
                    }
                    base / right_value
                }
            };
            return Some(Self::format_number(res.clamp(0.0, 100.0)));
        }

        // Percentage of the module total when the base is a byte value.
        if right_is_percent {
            let base_bytes = match left_parts {
                Some((v, mult, _)) => v * mult,
                None => return None,
            };
            let total = vars
                .get("total")
                .and_then(|t| Self::parse_size(t))
                .unwrap_or(base_bytes);
            let offset = total * right_value / 100.0;
            let res = match op {
                '+' => base_bytes + offset,
                '-' => base_bytes - offset,
                '*' => base_bytes * right_value / 100.0,
                _ => {
                    if right_value == 0.0 {
                        return None;
                    }
                    base_bytes / (right_value / 100.0)
                }
            };
            return Some(crate::utils::format_bytes(res.max(0.0) as u64));
        }

        let left_has_unit = left_parts.map(|(_, _, u)| u).unwrap_or(false);
        let bytes_mode = (left_has_unit && !left_is_percent) || right_has_unit;

        if bytes_mode {
            let (lv, lmult) = match left_parts {
                Some((v, m, _)) => (v, m),
                None => (left_raw.trim().parse::<f64>().ok()?, 1.0),
            };
            let base = lv * lmult;
            let offset = if is_random && !right_has_unit {
                // A unitless random range inherits the base's own unit.
                right_value * lmult
            } else {
                right_value * right_unit_mult
            };
            let res = match op {
                '+' => base + offset,
                '-' => base - offset,
                '*' => base * offset,
                _ => {
                    if offset == 0.0 {
                        return None;
                    }
                    base / offset
                }
            };
            return Some(crate::utils::format_bytes(res.max(0.0) as u64));
        }

        // Plain numeric arithmetic.
        let base = match left_parts {
            Some((v, m, _)) => v * m,
            None => left_raw.trim().parse::<f64>().ok()?,
        };
        let res = match op {
            '+' => base + right_value,
            '-' => base - right_value,
            '*' => base * right_value,
            _ => {
                if right_value == 0.0 {
                    return None;
                }
                base / right_value
            }
        };
        Some(Self::format_number(res))
    }

    /// Render `bytes` in one fixed unit: `power` 1/2/3 = K/M/G,
    /// `si` picks the 1000-based divisor and `KB`-style label,
    /// otherwise 1024-based `KiB`-style. Precision is the filter's
    /// built-in `default_digits` unless `[units] ndigits` overrides.
    fn format_unit(bytes: f64, power: u32, si: bool, default_digits: usize) -> String {
        Self::format_unit_with(bytes, power, si, default_digits, crate::utils::size_units())
    }

    fn format_unit_with(
        bytes: f64,
        power: u32,
        si: bool,
        default_digits: usize,
        units: crate::utils::SizeUnits,
    ) -> String {
        let base: f64 = if si { 1000.0 } else { 1024.0 };
        let label = match (power, si) {
            (1, true) => "KB",
            (2, true) => "MB",
            (_, true) => "GB",
            (1, false) => "KiB",
            (2, false) => "MiB",
            _ => "GiB",
        };
        let space = if units.space_before_unit { " " } else { "" };
        let digits = units.ndigits.map_or(default_digits, usize::from);
        let value = bytes / base.powi(power as i32);
        if digits == 0 {
            // Historical kib rounding: half away from zero, clamped
            // to u64 (float formatting would round half to even).
            format!("{}{space}{label}", value.round().max(0.0) as u64)
        } else {
            format!("{value:.digits$}{space}{label}")
        }
    }

    /// Multiplier for a unit word in arithmetic and size parsing.
    /// `kib`/`mib`/`gib`/`tib` are always binary; `kb`/`mb`/`gb`/`tb`
    /// and the single letters follow `[units] binary_prefix` (binary
    /// under the iec default, as historically).
    fn unit_multiplier(unit: &str) -> Option<f64> {
        Self::unit_multiplier_with(unit, crate::utils::size_units().si)
    }

    fn unit_multiplier_with(unit: &str, si: bool) -> Option<f64> {
        if unit.eq_ignore_ascii_case("b") || unit.eq_ignore_ascii_case("bytes") {
            return Some(1.0);
        }
        let base: f64 = if si { 1000.0 } else { 1024.0 };
        let (power, binary) = [
            ("kib", 1, true),
            ("mib", 2, true),
            ("gib", 3, true),
            ("tib", 4, true),
            ("k", 1, false),
            ("kb", 1, false),
            ("m", 2, false),
            ("mb", 2, false),
            ("g", 3, false),
            ("gb", 3, false),
            ("t", 4, false),
            ("tb", 4, false),
        ]
        .iter()
        .find_map(|&(name, power, binary)| {
            unit.eq_ignore_ascii_case(name).then_some((power, binary))
        })?;
        Some(if binary {
            1024f64.powi(power)
        } else {
            base.powi(power)
        })
    }

    /// Parses `"3.37 GiB"`, `"45%"`, `"1024"` into `(value, multiplier, had_unit)`.
    fn parse_size_parts(s: &str) -> Option<(f64, f64, bool)> {
        let s = s.trim().trim_end_matches('%');
        let mut parts = s.split_whitespace();
        let first = parts.next()?;
        if let Some(num) = size_number(first) {
            return match parts.next() {
                None => Some((num, 1.0, false)),
                Some(unit) => Some((num, Self::unit_multiplier(unit)?, true)),
            };
        }
        // Attached unit with no space: "8.0GB" (what modules print
        // with `[units] space_before_unit = false`).
        if parts.next().is_some() {
            return None;
        }
        let split = first.find(|c: char| c.is_ascii_alphabetic())?;
        let num = size_number(&first[..split])?;
        Some((num, Self::unit_multiplier(&first[split..])?, true))
    }

    fn parse_size(s: &str) -> Option<f64> {
        Self::parse_size_parts(s).map(|(v, mult, _)| v * mult)
    }

    fn format_number(v: f64) -> String {
        if (v - v.round()).abs() < 1e-9 {
            format!("{}", v.round() as i64)
        } else {
            let mut s = format!("{:.2}", v);
            while s.ends_with('0') {
                s.pop();
            }
            if s.ends_with('.') {
                s.pop();
            }
            s
        }
    }

    fn percent_of(vars: &HashMap<String, String>) -> f64 {
        vars.get("pct")
            .and_then(|s| s.trim().trim_end_matches('%').parse::<f64>().ok())
            .unwrap_or(0.0)
    }

    fn render_custom_bar<'p>(
        &self,
        pct: f64,
        mut parts: impl Iterator<Item = &'p str>,
        colorize: bool,
    ) -> String {
        let width = parts
            .next()
            .and_then(|w| w.parse::<usize>().ok())
            .unwrap_or(self.bar_width)
            .min(MAX_RENDER_WIDTH);
        let fill: &str = parts
            .next()
            .map(literal_parameter)
            .unwrap_or(&self.bar_fill);
        let empty: &str = parts
            .next()
            .map(literal_parameter)
            .unwrap_or(&self.bar_empty);

        let filled_count = ((pct / 100.0) * width as f64).round() as usize;
        let filled_count = filled_count.min(width);
        let empty_count = width.saturating_sub(filled_count);

        let mut bar =
            String::with_capacity(2 + filled_count * fill.len() + empty_count * empty.len() + 10);
        let colorize = colorize && !self.bar_mono;
        if colorize {
            bar.push_str(if pct < self.bar_yellow_at as f64 {
                "\x1b[32m"
            } else if pct <= self.bar_red_at as f64 {
                "\x1b[33m"
            } else {
                "\x1b[31m"
            });
        }
        bar.push('[');
        for _ in 0..filled_count {
            bar.push_str(fill);
        }
        for _ in 0..empty_count {
            bar.push_str(empty);
        }
        bar.push(']');
        if colorize {
            bar.push_str("\x1b[0m");
        }
        bar
    }

    fn format_date(fmt: &str) -> String {
        unsafe {
            let t = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&t, &mut tm).is_null() {
                return String::new();
            }
            let mut buf = [0u8; 128];
            let c_fmt = std::ffi::CString::new(fmt).unwrap_or_default();
            let len = libc::strftime(
                buf.as_mut_ptr() as *mut libc::c_char,
                buf.len(),
                c_fmt.as_ptr(),
                &tm,
            );
            if len > 0 {
                String::from_utf8_lossy(&buf[..len]).to_string()
            } else {
                String::new()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(template: &str, vars: &[(&str, &str)]) -> String {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        TemplateEngine::default().render(template, &vars)
    }

    #[test]
    fn bar_thresholds_and_mono() {
        let bar = |pct: &str, yellow: usize, red: usize, mono: bool| {
            let engine = TemplateEngine::default().with_bar_options(yellow, red, mono, false);
            let vars: HashMap<String, String> =
                [("pct".to_string(), pct.to_string())].into_iter().collect();
            engine.render("{bar_color}", &vars)
        };
        // Defaults: green < 60, yellow 60..=85, red > 85.
        assert!(bar("59", 60, 85, false).starts_with("\x1b[32m"));
        assert!(bar("60", 60, 85, false).starts_with("\x1b[33m"));
        assert!(bar("85", 60, 85, false).starts_with("\x1b[33m"));
        assert!(bar("86", 60, 85, false).starts_with("\x1b[31m"));
        // Custom thresholds move the boundaries.
        assert!(bar("70", 80, 90, false).starts_with("\x1b[32m"));
        assert!(bar("80", 80, 90, false).starts_with("\x1b[33m"));
        assert!(bar("91", 80, 90, false).starts_with("\x1b[31m"));
        // Mono: bar_color is a plain bar, no ANSI at any level.
        for pct in ["10", "70", "99"] {
            let out = bar(pct, 60, 85, true);
            assert!(!out.contains('\x1b'), "{pct}: {out:?}");
            assert!(out.starts_with('[') && out.ends_with(']'), "{out:?}");
        }
    }

    #[test]
    fn privacy_masks_env_identity() {
        let engine = TemplateEngine::default().with_bar_options(60, 85, false, true);
        let vars = HashMap::new();
        assert_eq!(
            engine.render("{env(USER)}@{env(HOSTNAME)} {env(HOME)}", &vars),
            "***@*** ~"
        );
        let engine = TemplateEngine::default();
        assert_ne!(engine.render("{env(HOME)}", &vars), "~");
    }

    #[test]
    fn filter_case_asymmetry_preserved() {
        // Case-insensitive group.
        assert_eq!(render("{name:UPPER}", &[("name", "abc")]), "ABC");
        assert_eq!(render("{name:GiB}", &[("name", "1073741824")]), "1.00 GiB");
        // Case-sensitive group: wrong case is an unknown filter (no-op).
        assert_eq!(render("{name:Truncate(2)}", &[("name", "abc")]), "abc");
        assert_eq!(render("{name:truncate(2)}", &[("name", "abc")]), "a…");
        assert_eq!(render("{empty:DEFAULT('x')}", &[("empty", "")]), "");
        assert_eq!(render("{empty:default('x')}", &[("empty", "")]), "x");
        assert_eq!(render("{name:PAD_LEFT(5)}", &[("name", "abc")]), "abc");
    }

    #[test]
    fn unit_filters_gb_follows_binary_prefix_gib_always_binary() {
        use crate::utils::SizeUnits;
        let gib = 1073741824.0;
        let d = SizeUnits::default();
        // Default (iec): gb is the historical alias of gib.
        assert_eq!(
            TemplateEngine::format_unit_with(gib, 3, false, 2, d),
            "1.00 GiB"
        );
        assert_eq!(
            TemplateEngine::format_unit_with(1536.0, 2, false, 1, d),
            "0.0 MiB"
        );
        assert_eq!(
            TemplateEngine::format_unit_with(1536.0, 1, false, 0, d),
            "2 KiB"
        );
        assert_eq!(
            TemplateEngine::format_unit_with(512.0, 1, false, 0, d),
            "1 KiB"
        );
        // si: gb/mb/kb divide by 1000^n and say so; gib stays binary.
        let si = SizeUnits { si: true, ..d };
        assert_eq!(
            TemplateEngine::format_unit_with(gib, 3, true, 2, si),
            "1.07 GB"
        );
        assert_eq!(
            TemplateEngine::format_unit_with(gib, 3, false, 2, si),
            "1.00 GiB"
        );
        assert_eq!(
            TemplateEngine::format_unit_with(1_500_000.0, 2, true, 1, si),
            "1.5 MB"
        );
        assert_eq!(
            TemplateEngine::format_unit_with(1500.0, 1, true, 0, si),
            "2 KB"
        );
        // ndigits overrides every filter's built-in precision.
        let n3 = SizeUnits {
            ndigits: Some(3),
            ..d
        };
        assert_eq!(
            TemplateEngine::format_unit_with(gib, 3, false, 2, n3),
            "1.000 GiB"
        );
        assert_eq!(
            TemplateEngine::format_unit_with(1536.0, 1, false, 0, n3),
            "1.500 KiB"
        );
        let nospace = SizeUnits {
            space_before_unit: false,
            ..d
        };
        assert_eq!(
            TemplateEngine::format_unit_with(gib, 3, false, 2, nospace),
            "1.00GiB"
        );
        // Arithmetic/parsing multipliers follow the same rule.
        assert_eq!(
            TemplateEngine::unit_multiplier_with("GB", false),
            Some(1073741824.0)
        );
        assert_eq!(TemplateEngine::unit_multiplier_with("GB", true), Some(1e9));
        assert_eq!(
            TemplateEngine::unit_multiplier_with("GiB", true),
            Some(1073741824.0)
        );
        assert_eq!(
            TemplateEngine::unit_multiplier_with("k", true),
            Some(1000.0)
        );
        assert_eq!(
            TemplateEngine::unit_multiplier_with("bytes", true),
            Some(1.0)
        );
        assert_eq!(TemplateEngine::unit_multiplier_with("parsecs", true), None);
        // Attached units parse (space_before_unit = false output).
        assert_eq!(render("{used:gib}", &[("used", "1.00GiB")]), "1.00 GiB");
        assert_eq!(render("{used:raw}", &[("used", "2KiB")]), "2048");
    }

    #[test]
    fn noop_filter_stages_pass_through() {
        let vars = &[("name", "abc")];
        assert_eq!(render("{name:default('x')}", vars), "abc");
        assert_eq!(render("{name:truncate(10)}", vars), "abc");
        assert_eq!(render("{name:pad_left(2)}", vars), "abc");
        assert_eq!(render("{name:pad_right(5)}", vars), "abc  ");
        assert_eq!(render("{name:remove('z')}", vars), "abc");
        assert_eq!(render("{name:replace('z','y')}", vars), "abc");
        assert_eq!(render("{name:replace('b','y')}", vars), "ayc");
        assert_eq!(
            render("plain text, no braces", vars),
            "plain text, no braces"
        );
        assert_eq!(render("{name} and {name:upper}", vars), "abc and ABC");
    }

    #[test]
    fn chained_replace_growth_is_bounded() {
        // Fuzzing find: chained empty-pattern replaces multiply the
        // value length every stage and hang/OOM within ~10 stages.
        let mut template = String::from("{name");
        for _ in 0..30 {
            template.push_str(":replace('','bb')");
        }
        template.push('}');
        let out = render(&template, &[("name", "AMD Ryzen 7 5800X")]);
        assert!(out.len() <= MAX_REPLACE_RESULT, "len {}", out.len());
        // Ordinary replaces are unaffected.
        assert_eq!(render("{name:replace('','-')}", &[("name", "ab")]), "-a-b-");
        assert_eq!(
            render("{name:replace('a','aa')}", &[("name", "aaa")]),
            "aaaaaa"
        );
    }

    #[test]
    fn conditional_blocks_follow_variable_presence() {
        // Present and non-empty.
        let vars = &[("name", "RTX"), ("driver", "nvidia")];
        assert_eq!(
            render("{name}{?driver} ({driver}){?}", vars),
            "RTX (nvidia)"
        );
        assert_eq!(render("{name}{/driver} (no driver){/}", vars), "RTX");
        // Present but empty counts as absent.
        let vars = &[("name", "RTX"), ("driver", "")];
        assert_eq!(render("{name}{?driver} ({driver}){?}", vars), "RTX");
        assert_eq!(
            render("{name}{/driver} (no driver){/}", vars),
            "RTX (no driver)"
        );
        // Absent entirely.
        let vars = &[("name", "RTX")];
        assert_eq!(render("{name}{?driver} ({driver}){?}", vars), "RTX");
        assert_eq!(
            render("{name}{/driver} (no driver){/}", vars),
            "RTX (no driver)"
        );
        // A whitespace value is non-empty; digit-led names work.
        assert_eq!(render("{?driver}yes{?}", &[("driver", " ")]), "yes");
        assert_eq!(render("{?1m}{1m}{?}", &[("1m", "0.42")]), "0.42");
        // Built-ins are not variables: the condition is false.
        assert_eq!(render("{?red}red{?}{/red}plain{/}", vars), "plain");
    }

    #[test]
    fn conditional_blocks_nest_and_skip_evaluation() {
        let vars = &[("a", "1"), ("b", ""), ("name", "abc")];
        assert_eq!(render("{?a}A{/b}B{/}{?b}C{?}D{?}", vars), "ABD");
        assert_eq!(
            render("{?a}A{?b}B{?}C{?}", &[("a", "1"), ("b", "2")]),
            "ABC"
        );
        // Suppressed expressions are not evaluated: no literal
        // fallback for unknown variables, no filter output.
        assert_eq!(render("{?missing}{unknown} {name:upper}{?}ok", vars), "ok");
        // Sequential blocks and text around them.
        assert_eq!(render("x{?a}y{?}z{/a}w{/}", vars), "xyz");
    }

    #[test]
    fn malformed_conditionals_render_as_legacy_text() {
        let vars = &[("name", "abc")];
        // Unclosed block, stray close, mismatched close, bad name:
        // byte-identical to the pre-conditional renderer.
        assert_eq!(render("{?name} ({name})", vars), "?name (abc)");
        assert_eq!(render("value {?} end", vars), "value ? end");
        assert_eq!(render("{/} end", vars), "/ end");
        assert_eq!(render("{?name}x{/}", vars), "?namex/");
        assert_eq!(render("{?na me}x{?}", vars), "?na mex?");
        assert_eq!(render("{/home/user}", vars), "/home/user");
        // Nesting past the cap is malformed too, not a stack growth.
        let deep =
            "{?name}".repeat(MAX_CONDITIONAL_DEPTH + 1) + &"{?}".repeat(MAX_CONDITIONAL_DEPTH + 1);
        assert!(render(&deep, vars).starts_with("?name"));
        let at_cap =
            "{?name}".repeat(MAX_CONDITIONAL_DEPTH) + "x" + &"{?}".repeat(MAX_CONDITIONAL_DEPTH);
        assert_eq!(render(&at_cap, vars), "x");
    }

    #[test]
    fn templates_without_conditionals_are_unchanged() {
        let vars = &[("name", "abc"), ("used", "1.00 GiB")];
        for (template, expected) in [
            ("plain text, no braces", "plain text, no braces"),
            ("{name} and {name:upper}", "abc and ABC"),
            ("{used} / {total}", "1.00 GiB / total"),
            ("{name:replace('b','{?')}", "a{?c"),
            ("{name:replace('b','?')}", "a?c"),
            ("100% {Wi-Fi}", "100% Wi-Fi"),
        ] {
            assert_eq!(render(template, vars), expected, "{template}");
        }
    }

    #[test]
    fn arithmetic_reuses_parsed_left() {
        assert_eq!(render("{pct + 5%}", &[("pct", "45%")]), "50");
        assert_eq!(render("{used + 1}", &[("used", "1,024")]), "1025");
        assert_eq!(
            render("{used + 1 GiB}", &[("used", "1.00 GiB")]),
            "2.00 GiB"
        );
    }
}
