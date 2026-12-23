use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let fgbg = crate::utils::env_bytes(c"COLORFGBG")?;
    let bg = fgbg.rsplit(|&b| b == b';').next()?;
    let bg = trim_ascii(bg);
    let bg_num = crate::utils::parse_u64_exact(bg)?;
    if bg_num >= 16 {
        return None;
    }
    let theme = if bg_num <= 6 || bg_num == 8 {
        "dark"
    } else {
        "light"
    };
    let mut vars = HashMap::with_capacity(2);
    vars.insert("theme".into(), theme.to_string());
    vars.insert("t".into(), theme.to_string());
    Some((theme.to_string(), vars))
}

fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let stop = bytes
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |i| i + 1);
    &bytes[start..stop]
}
