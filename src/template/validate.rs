use super::{
    Conditional, Filter, MAX_CONDITIONAL_DEPTH, Syntax, TemplateEngine, arithmetic_operator,
    call_head, conditional_token, expression_end, pipeline_separator, size_number, split_top_level,
};

pub(super) fn template(mut source: &str) -> Result<(), String> {
    let mut offset = 0;
    // Open conditional blocks: (negative, byte position of the marker,
    // variable name), innermost last. The runtime renderer is lenient
    // with malformed markers (legacy literal output); the checker is
    // where the mistake is reported.
    let mut conditionals: Vec<(bool, usize, &str)> = Vec::new();
    while let Some(i) = source.bytes().position(|b| matches!(b, b'{' | b'}')) {
        let position = offset + i + 1;
        let error = |message: &str| format!("template byte {position}: {message}");
        if source.as_bytes()[i] == b'}' {
            return Err(error("unexpected '}'"));
        }
        source = &source[i + 1..];
        let end = expression_end(source, true).map_err(error)?;
        let raw_expr = &source[..end];
        match conditional_token(raw_expr) {
            Some(Ok(Conditional::Open { negative, var })) => {
                if conditionals.len() == MAX_CONDITIONAL_DEPTH {
                    return Err(error("conditional blocks nested too deeply"));
                }
                conditionals.push((negative, position, var));
            }
            Some(Ok(Conditional::Close { negative })) => {
                let marker = if negative { "{/}" } else { "{?}" };
                match conditionals.pop() {
                    Some((open_negative, _, _)) if open_negative == negative => {}
                    Some((open_negative, open_position, var)) => {
                        let open = if open_negative { "{/var}" } else { "{?var}" };
                        return Err(error(&format!(
                            "conditional close '{marker}' does not match '{open}' for variable '{var}' opened at template byte {open_position}"
                        )));
                    }
                    None => {
                        return Err(error(&format!(
                            "conditional close '{marker}' without a matching open block"
                        )));
                    }
                }
            }
            Some(Err(())) => {
                return Err(error(
                    "conditional variable must be a plain variable name, as in '{?driver}…{?}' or '{/driver}…{/}'",
                ));
            }
            None => {
                expression(raw_expr.trim()).map_err(|message| error(&message))?;
            }
        }
        offset = position + end + 1;
        source = &source[end + 1..];
    }
    if let Some((negative, position, var)) = conditionals.pop() {
        let (open, close) = if negative {
            ("{/var}", "{/}")
        } else {
            ("{?var}", "{?}")
        };
        return Err(format!(
            "template byte {position}: unclosed conditional block '{open}' for variable '{var}' (missing '{close}')"
        ));
    }
    Ok(())
}

fn expression(mut expr: &str) -> Result<(), String> {
    loop {
        if expr.is_empty() {
            return Err("empty expression".into());
        }
        if let Some(separator) = pipeline_separator(expr) {
            let mut stages = split_top_level(expr, separator);
            expr = stages.next().unwrap();
            if expr.is_empty() {
                return Err("empty expression".into());
            }
            if matches!(expr, "bar" | "bar_color") {
                return bar(expr, stages);
            }
            for stage in stages {
                filter(stage)?;
            }
        }

        // Unknown bare expressions are valid: they may be variables supplied by a
        // collector or literal text. Only explicit calls dispatch by name.
        if expr.starts_with(['\'', '"']) {
            return Ok(());
        }
        let Some((name, rest)) = call_head(expr) else {
            return bare_expression(expr);
        };
        let inner = call_arguments(name, rest)?;
        let mut args = arguments(inner);
        match name {
            "bar" | "bar_color" => return bar(name, args),
            "env" => return exact_args("function", name, args, 1, 0, false),
            // The renderer passes the complete format to strftime; unquoted
            // commas can be literal parts of a date format.
            "date" | "time" if !inner.trim().is_empty() => return Ok(()),
            "date" | "time" => return Err(format!("function '{name}' needs a date format")),
            _ => {
                let base = args.next();
                filter_args("function", name, args, 1)?;
                let Some(base) = base else {
                    return Err(format!("function '{name}' needs an input argument"));
                };
                // A pipeline evaluates its primary directly, but the first
                // argument of a generic call starts a new full expression.
                expr = base;
            }
        }
    }
}

fn call_arguments<'a>(name: &str, rest: &'a str) -> Result<&'a str, String> {
    let mut syntax = Syntax::default();
    for (i, byte) in rest.bytes().enumerate() {
        if byte == b')' && syntax.at_top() {
            return if i + 1 == rest.len() {
                Ok(&rest[..i])
            } else {
                Err(format!("unexpected text after call to '{name}'"))
            };
        }
        syntax.advance(byte);
    }
    Err(format!("missing closing ')' in call to '{name}'"))
}

fn arguments(inner: &str) -> impl Iterator<Item = &str> {
    (!inner.trim().is_empty())
        .then_some(inner)
        .into_iter()
        .flat_map(|s| split_top_level(s, b','))
}

fn filter(stage: &str) -> Result<(), String> {
    if stage.is_empty() {
        return Err("empty filter stage".into());
    }
    if let Some((name, rest)) = call_head(stage) {
        filter_args("filter", name, arguments(call_arguments(name, rest)?), 0)
    } else {
        filter_args("filter", stage, std::iter::empty(), 0)
    }
}

fn filter_args<'a>(
    kind: &str,
    name: &str,
    args: impl Iterator<Item = &'a str>,
    input: usize,
) -> Result<(), String> {
    use Filter::*;
    let (count, numeric) = match Filter::named(name) {
        Some(Bar | BarColor) if matches!(name, "bar" | "bar_color") && input == 0 => {
            return bar(name, args);
        }
        Some(Truncate | PadLeft | PadRight | Round) => (1, true),
        Some(Remove | Default) => (1, false),
        Some(Replace) => (2, false),
        Some(_) => (0, false),
        None => return Err(format!("unknown {kind} '{name}'")),
    };
    exact_args(kind, name, args, count + input, input, numeric)
}

fn exact_args<'a>(
    kind: &str,
    name: &str,
    args: impl Iterator<Item = &'a str>,
    count: usize,
    input: usize,
    numeric: bool,
) -> Result<(), String> {
    let mut seen = input;
    for arg in args {
        seen += 1;
        if seen > count {
            break;
        }
        if arg.is_empty() {
            return Err(format!("empty argument to {kind} '{name}'"));
        }
        if numeric && arg.parse::<usize>().is_err() {
            return Err(format!(
                "{kind} '{name}' expects a non-negative integer argument"
            ));
        }
    }
    if seen != count {
        return Err(format!("{kind} '{name}' expects {count} argument(s)"));
    }
    Ok(())
}

fn bar<'a>(name: &str, mut args: impl Iterator<Item = &'a str>) -> Result<(), String> {
    let Some(width) = args.next() else {
        return Ok(());
    };
    if width.parse::<usize>().is_err() {
        return Err(format!("'{name}' width must be a non-negative integer"));
    }
    match (args.next(), args.next(), args.next()) {
        (None, None, None) => Ok(()),
        (Some(fill), Some(empty), None)
            if name == "bar" && !fill.is_empty() && !empty.is_empty() =>
        {
            Ok(())
        }
        _ if name == "bar" => Err("'bar' expects a width or width, fill and empty".into()),
        _ => Err("'bar_color' expects only a width".into()),
    }
}

fn bare_expression(expr: &str) -> Result<(), String> {
    let operator = arithmetic_operator(expr);
    if let Some((low, high)) = expr.split_once("..") {
        // An operator before the range belongs to the enclosing arithmetic.
        let standalone = number_like(low.trim())
            && (low.trim().parse::<f64>().is_ok() || operator.is_none_or(|i| i >= low.len()));
        if standalone || (operator.is_none_or(|i| i >= low.len()) && number_like(high.trim())) {
            return range(expr, false).map(|_| ());
        }
    }
    if expr.parse::<f64>().is_ok() {
        return Ok(());
    }
    let Some(i) = operator else { return Ok(()) };
    let before = &expr[..i];
    let after = &expr[i + 1..];
    let left = before.trim_end();
    let right = after.trim_start();
    let op = expr.as_bytes()[i];
    let left_number = number_like(left);
    let separated = left.len() != before.len() || right.len() != after.len();
    // Preserve fallback text like `N/A`, `Wi-Fi`, and `C++`. An operator
    // separated by whitespace or followed by a numeric RHS is distinguishable
    // from those unquoted literals. A trailing operator is an incomplete sum.
    if !(left_number || is_variable(left)) || !(separated || right.is_empty() || number_like(right))
    {
        return Ok(());
    }
    if left_number {
        operand(left).map_err(|message| format!("invalid left operand: {message}"))?;
    }
    let zero = if right.contains("..") {
        let (low, high) = range(right, true)?;
        low == 0.0 && high == 0.0
    } else {
        operand(right).map_err(|message| format!("invalid right operand: {message}"))? == 0.0
    };
    if op == b'/' && zero {
        return Err("division by zero".into());
    }
    Ok(())
}

fn is_variable(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c == '_' || c.is_alphabetic())
        && chars.all(|c| c == '_' || c.is_alphanumeric())
}

fn number_like(s: &str) -> bool {
    let s = s.strip_prefix(['+', '-']).unwrap_or(s);
    s.trim_start_matches('.')
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_digit)
}

fn operand(text: &str) -> Result<f64, String> {
    let percent = text.strip_suffix('%');
    let mut words = percent.unwrap_or(text).split_whitespace();
    let value = words
        .next()
        .and_then(size_number)
        .filter(|value| value.is_finite())
        .ok_or_else(|| "expected a finite number".to_string())?;
    check_unit(words.next(), percent.is_some(), words.next(), true)?;
    Ok(value)
}

fn range(text: &str, arithmetic: bool) -> Result<(f64, f64), String> {
    let (low, high) = text.split_once("..").unwrap();
    let high = high.trim();
    let percent = high.strip_suffix('%');
    let mut words = percent.unwrap_or(high).split_whitespace();
    let endpoints = words.next().and_then(|high| {
        let low = low.trim().parse::<f64>().ok()?;
        let high = high.parse::<f64>().ok()?;
        (low.is_finite() && high.is_finite()).then_some((low, high))
    });
    let (low, high_value) =
        endpoints.ok_or_else(|| "random range needs two finite numbers".to_string())?;
    if low > high_value {
        return Err("random range starts above its end".into());
    }
    check_unit(words.next(), percent.is_some(), words.next(), arithmetic)?;
    Ok((low, high_value))
}

fn check_unit(
    unit: Option<&str>,
    percent_suffix: bool,
    extra: Option<&str>,
    arithmetic: bool,
) -> Result<(), String> {
    if extra.is_some() || percent_suffix && unit.is_some() {
        return Err("unexpected text after numeric value or unit".into());
    }
    if let Some(unit) = unit
        && arithmetic
        && TemplateEngine::unit_multiplier(unit).is_none()
        && !unit.eq_ignore_ascii_case("percent")
        && unit != "%"
        && !unit.eq_ignore_ascii_case("byte")
    {
        return Err(format!("unknown arithmetic unit '{unit}'"));
    }
    Ok(())
}

const BUILTIN_NAMES: &[&str] = &[
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "black",
    "bright_red",
    "bright_green",
    "bright_yellow",
    "bright_blue",
    "bright_magenta",
    "bright_cyan",
    "bright_white",
    "gray",
    "grey",
    "bold",
    "reset",
    "bar",
    "bar_color",
    "b",
];

pub(super) fn variables(template: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = template;
    while let Some(i) = rest.bytes().position(|b| b == b'{') {
        rest = &rest[i + 1..];
        let Ok(end) = expression_end(rest, true) else {
            break;
        };
        collect_variables(rest[..end].trim(), &mut out);
        rest = &rest[end + 1..];
    }
    out
}

fn collect_variables(expr: &str, out: &mut Vec<String>) {
    if expr.is_empty() || expr.starts_with(['\'', '"']) {
        return;
    }
    // A conditional reads its variable exactly like `{var}` does, so
    // the unknown-variable warning covers `{?var}` / `{/var}` too.
    if let Some(token) = conditional_token(expr) {
        if let Ok(Conditional::Open { var, .. }) = token {
            push_variable(out, var);
        }
        return;
    }
    if let Some(separator) = pipeline_separator(expr) {
        let mut stages = split_top_level(expr, separator);
        if let Some(primary) = stages.next() {
            collect_variables(primary, out);
        }
        return;
    }
    if BUILTIN_NAMES.contains(&expr) {
        return;
    }
    if let Some((name, rest)) = call_head(expr)
        && let Some(inner) = rest.strip_suffix(')')
    {
        match name {
            // Built-ins consume raw arguments, not variables.
            "env" | "date" | "time" | "bar" | "bar_color" => return,
            _ => {
                let first =
                    super::split_top_level_once(inner, b',').map_or(inner, |(first, _)| first);
                collect_variables(first.trim(), out);
                return;
            }
        }
    }
    if let Some(i) = arithmetic_operator(expr) {
        let left = expr[..i].trim();
        let right = expr[i + 1..].trim();
        // Mirror the validator: `Wi-Fi` and friends are literal text, not
        // subtraction, unless the operator is separated or numeric.
        let separated = expr[..i].len() != left.len() || expr[i + 1..].len() != right.len();
        if (separated || right.is_empty() || number_like(right))
            && is_variable(left)
            && !BUILTIN_NAMES.contains(&left)
        {
            push_variable(out, left);
        }
        return;
    }
    if expr.contains("..") || expr.parse::<f64>().is_ok() {
        return;
    }
    if is_variable(expr) {
        push_variable(out, expr);
    }
}

fn push_variable(out: &mut Vec<String>, name: &str) {
    if !out.iter().any(|seen| seen == name) {
        out.push(name.to_string());
    }
}

#[cfg(test)]
mod tests {
    use crate::template::{TemplateEngine, validate};
    use std::collections::HashMap;

    #[test]
    fn accepts_documented_forms_and_does_not_render() {
        for template in [
            "{upper(name)} {trunc(name, 20)} {bar(15, '=', '-')} {bar:15:=:-}",
            "{name | remove('(R)') | trunc(20)} {name:remove('Intel(R) '):upper}",
            "{date(%a, %H:%M:%S)} {env(NOT_LOOKED_UP)} {replace(upper(name), '(', 'a:|,}')}",
            "{used:gib} {gib(used)} {pct:round(1)} {freq:default('N/A')}",
            "{used + 2 GiB} {used - 500 MiB} {used * 2} {used / 2} {used + 2%}",
            "{pct + 5%} {pct - 2%} {pct * 1.5} {pct + 2..5%} {used + 2..4 GiB} {2..4 GiB}",
            "{used + 2 byte} {pct + 2 percent} {-4..-2 GiB}",
            "{Wi-Fi} {N/A} {C++} {unknown_var} {some literal (with parentheses)} {Sam's system}",
        ] {
            assert_eq!(validate(template), Ok(()), "{template}");
        }
        assert_eq!(validate(&format!("{{bar({})}}", usize::MAX)), Ok(()));
    }

    #[test]
    fn quoted_delimiters_reach_the_renderer_as_arguments() {
        let vars = HashMap::from([("name".to_string(), "Intel(R),+".to_string())]);
        let template = "{name:remove('('):replace('),', '}:|,')} {trunc(upper(name), 5)}";
        assert_eq!(validate(template), Ok(()));
        assert_eq!(
            TemplateEngine::default().render(template, &vars),
            "IntelR}:|,+ INTE…"
        );
    }

    #[test]
    fn title_filter_normalizes_whitespace_and_uppercases_unicode_initials() {
        let vars = HashMap::from([("name".to_string(), "  café\télan   ßeta  ".to_string())]);
        assert_eq!(
            TemplateEngine::default().render("{name:title}", &vars),
            "Café Élan SSeta"
        );
    }

    #[test]
    fn accepts_conditional_blocks() {
        for template in [
            "{name}{?driver} ({driver}){?}",
            "{name}{/driver} (no driver){/}",
            "{?a}A{/b}B{/}{?b}C{?}D{?}",
            "{?1m}{1m}{?}",
            "{?a}{name:replace('}','{?')}{?}",
        ] {
            assert_eq!(validate(template), Ok(()), "{template}");
        }
    }

    #[test]
    fn rejects_malformed_conditional_blocks() {
        for (template, expected) in [
            ("{?driver} ({driver})", "unclosed conditional block"),
            ("{/driver} (no driver)", "unclosed conditional block"),
            ("value {?} end", "without a matching open block"),
            ("{/} end", "without a matching open block"),
            ("{?driver}x{/}", "does not match"),
            ("{/driver}x{?}", "does not match"),
            ("{?na me}x{?}", "plain variable name"),
            ("{?driver|upper}x{?}", "plain variable name"),
            ("{? driver}x{?}", "plain variable name"),
        ] {
            let error = validate(template).expect_err(template);
            assert!(error.contains(expected), "{template}: {error}");
        }
        let deep = "{?a}".repeat(super::MAX_CONDITIONAL_DEPTH + 1)
            + &"{?}".repeat(super::MAX_CONDITIONAL_DEPTH + 1);
        let error = validate(&deep).expect_err("too deep");
        assert!(error.contains("nested too deeply"), "{error}");
    }

    #[test]
    fn extracts_template_variables() {
        use crate::template::template_variables;
        assert_eq!(
            template_variables(
                "{used + 2 GiB} {total|gib} {upper(name)} {bar} {red} {env(HOME)} {date(%Y)} {2..4 GiB} {pct:round(1)}"
            ),
            ["used", "total", "name", "pct"]
        );
        assert!(template_variables("plain text {Wi-Fi}").is_empty());
        // Condition variables are reads too, deduplicated with the body.
        assert_eq!(
            template_variables("{name}{?driver} ({driver}){?}{/fallback}none{/}"),
            ["name", "driver", "fallback"]
        );
    }

    #[test]
    fn rejects_malformed_expressions_without_runtime_values() {
        for (template, expected) in [
            ("é }", "byte 4"),
            ("{name", "closing '}'"),
            ("{name}}", "unexpected '}'"),
            ("{{name}}", "nested braces"),
            ("{}", "empty expression"),
            ("{name | }", "empty filter"),
            ("{ | upper}", "empty expression"),
            ("{name:uppr}", "unknown filter"),
            ("{uppr(name)}", "unknown function"),
            ("{uppr()}", "unknown function"),
            ("{upper(trunc(name))}", "expects 2 argument"),
            ("{upper(name, 2)}", "expects 1 argument"),
            ("{upper(name)trim(value)}", "unexpected text after call"),
            ("{upper(name}", "closing ')'"),
            ("{upper(name))}", "unexpected ')'"),
            ("{name | remove('()}", "unterminated quoted text"),
            ("{name:replace('x',)}", "empty argument"),
            ("{pad_left(name, -1)}", "non-negative integer"),
            ("{bar_color:15:=:-}", "only a width"),
            ("{env(PATH, HOME)}", "expects 1 argument"),
            ("{used + nope}", "invalid right operand"),
            ("{used/}", "invalid right operand"),
            ("{used + 2%%}", "invalid right operand"),
            ("{used + 1 GiB stray}", "unexpected text"),
            ("{used + 1 GBZ}", "unknown arithmetic unit"),
            ("{used / 0}", "division by zero"),
            ("{used + 4..2 GiB}", "above its end"),
            ("{used + 1..invalid}", "needs two finite numbers"),
        ] {
            let error = validate(template).expect_err(template);
            assert!(error.contains(expected), "{template}: {error}");
        }
    }
}
