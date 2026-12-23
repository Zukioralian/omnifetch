use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut panels = Vec::new();
    let mut first_pct = None;
    let mut line = [0u8; 64];

    let opened = crate::utils::scan_dir(c"/sys/class/backlight", |name, dirfd| {
        let parse = |suffix: &[u8], line: &mut [u8; 64]| -> Option<f64> {
            let n = crate::utils::read_line_at(dirfd, name, suffix, line)?;
            // Integer fast path, float strings still accepted as before.
            crate::utils::parse_u64_exact(&line[..n])
                .map(|v| v as f64)
                .or_else(|| std::str::from_utf8(&line[..n]).ok()?.parse::<f64>().ok())
        };
        let cur = parse(b"/brightness", &mut line);
        let max = parse(b"/max_brightness", &mut line);
        if let (Some(c), Some(m)) = (cur, max)
            && m > 0.0
        {
            let pct = ((c / m) * 100.0).round() as u64;
            if first_pct.is_none() {
                first_pct = Some(pct);
            }
            panels.push((String::from_utf8_lossy(name).into_owned(), pct));
        }
    });
    if !opened {
        return None;
    }

    let pct = first_pct?;
    let display = if panels.len() == 1 {
        format!("{}%", pct)
    } else {
        panels
            .iter()
            .map(|(n, p)| format!("{}: {}%", n, p))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let mut vars = HashMap::with_capacity(1);
    vars.insert("pct".into(), pct.to_string());
    Some((display, vars))
}
