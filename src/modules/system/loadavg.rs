use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Shared /proc/loadavg snapshot with cpuusage.
    let snapshot = crate::utils::loadavg_bytes().and_then(|bytes| std::str::from_utf8(bytes).ok());
    let (l1, l5, l15) = if let Some(content) = snapshot {
        let mut it = content.split_ascii_whitespace();
        (
            it.next()?.to_string(),
            it.next()?.to_string(),
            it.next()?.to_string(),
        )
    } else {
        let mut info: libc::sysinfo = unsafe { std::mem::zeroed() };
        if unsafe { crate::utils::raw_sys::sys_sysinfo(&mut info) } != 0 {
            return None;
        }
        let scale = (1u64 << 16) as f64;
        (
            format!("{:.2}", info.loads[0] as f64 / scale),
            format!("{:.2}", info.loads[1] as f64 / scale),
            format!("{:.2}", info.loads[2] as f64 / scale),
        )
    };

    let display = format!("{}, {}, {}", l1, l5, l15);
    let mut vars = HashMap::with_capacity(3);
    vars.insert("1m".into(), l1);
    vars.insert("5m".into(), l5);
    vars.insert("15m".into(), l15);
    Some((display, vars))
}
