use std::collections::HashMap;

fn read_config(path: &[u8]) -> Option<String> {
    let mut buf = [0u8; 8192];
    let content = crate::utils::read_file_at_cow(libc::AT_FDCWD, path, b"", &mut buf)?;
    std::str::from_utf8(&content).ok().map(str::to_owned)
}

fn join_home(home: &[u8], rel: &[u8]) -> Vec<u8> {
    if home.is_empty() {
        return rel.to_vec();
    }
    let mut path = home.to_vec();
    if !path.ends_with(b"/") {
        path.push(b'/');
    }
    path.extend_from_slice(rel);
    path
}

fn find_line(path: &[u8], prefix: &str) -> Option<String> {
    let content = read_config(path)?;
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix(prefix) {
            let value = rest.trim().trim_matches('"').trim_matches('\'').to_string();
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    None
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let home = crate::utils::env_bytes(c"HOME")?;

    let kitty = join_home(home, b".config/kitty/kitty.conf");
    if let Some(font) = find_line(&kitty, "font_family") {
        return Some(build(font));
    }

    let alacritty = join_home(home, b".config/alacritty/alacritty.toml");
    if let Some(content) = read_config(&alacritty) {
        for line in content.lines() {
            if let Some((key, value)) = line.split_once('=')
                && key.trim() == "family"
            {
                let font = value.trim().trim_matches('"').to_string();
                if !font.is_empty() {
                    return Some(build(font));
                }
            }
        }
    }

    let foot = join_home(home, b".config/foot/foot.ini");
    if let Some(font) = find_line(&foot, "font") {
        return Some(build(font));
    }

    let wezterm = join_home(home, b".config/wezterm/wezterm.lua");
    if let Some(content) = read_config(&wezterm) {
        for line in content.lines() {
            let line = line.trim();
            if (line.contains("font =") || line.contains("font="))
                && let Some(start) = line.find('"')
                && let Some(end) = line[start + 1..].find('"')
            {
                return Some(build(line[start + 1..start + 1 + end].to_string()));
            }
        }
    }

    None
}

fn build(font: String) -> (String, HashMap<String, String>) {
    let mut vars = HashMap::with_capacity(3);
    vars.insert("name".into(), font.clone());
    vars.insert("n".into(), font.clone());
    vars.insert("font".into(), font.clone());
    (font, vars)
}
