use std::collections::HashMap;
use std::fmt::Write as _;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut pools: Vec<(String, String)> = Vec::new();
    let mut line = [0u8; 128];
    let opened = crate::utils::scan_dir(c"/proc/spl/kstat/zfs", |name, dirfd| {
        if let Some(n) = crate::utils::read_line_at(dirfd, name, b"/state", &mut line)
            && n > 0
        {
            pools.push((
                String::from_utf8_lossy(name).into_owned(),
                String::from_utf8_lossy(&line[..n]).into_owned(),
            ));
        }
    });
    if !opened || pools.is_empty() {
        return None;
    }
    pools.sort();
    let mut vars = HashMap::with_capacity(2 + pools.len());
    let mut display = String::new();
    for (index, (name, state)) in pools.iter().enumerate() {
        if index > 0 {
            display.push_str(", ");
        }
        write!(&mut display, "{}: {}", name, state).unwrap();
    }
    vars.insert("pools".into(), display.clone());
    vars.insert("count".into(), pools.len().to_string());
    for (name, state) in &pools {
        vars.insert(format!("{}_state", name), state.clone());
    }
    Some((display, vars))
}
