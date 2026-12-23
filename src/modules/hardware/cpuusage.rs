use std::collections::HashMap;

fn online_cpu_count(list: &str) -> Option<u64> {
    list.trim().split(',').try_fold(0u64, |count, range| {
        let width = if let Some((first, last)) = range.split_once('-') {
            let first = first.parse::<u64>().ok()?;
            let last = last.parse::<u64>().ok()?;
            last.checked_sub(first)?.checked_add(1)?
        } else {
            range.parse::<u64>().ok()?;
            1
        };
        count.checked_add(width)
    })
}

fn estimate(loadavg: &str, cpus: u64) -> Option<u64> {
    let load = loadavg
        .split_ascii_whitespace()
        .next()?
        .parse::<f64>()
        .ok()?;
    if cpus == 0 || !load.is_finite() || load < 0.0 {
        return None;
    }
    Some((100.0 * load / cpus as f64).min(100.0).round() as u64)
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Shared loadavg + cpu/online snapshots with loadavg/cpucache.
    let loadavg = std::str::from_utf8(crate::utils::loadavg_bytes()?).ok()?;
    // Match the system-wide load, not the affinity of this process. Fall back
    // to libc's online CPU count on systems without the sysfs CPU list.
    let cpus = crate::utils::cpu_online_bytes()
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .and_then(online_cpu_count)
        .or_else(|| u64::try_from(unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) }).ok())?;
    let pct = estimate(loadavg, cpus)?.to_string();
    let display = format!("~{pct}%");
    let vars = HashMap::from([
        ("pct".into(), pct.clone()),
        ("p".into(), pct.clone()),
        ("usage".into(), pct),
    ]);
    Some((display, vars))
}

#[cfg(test)]
mod tests {
    use super::{estimate, online_cpu_count};

    #[test]
    fn uses_one_minute_load_per_online_cpu_and_caps_the_percent() {
        let cpus = online_cpu_count("0-1,4,7\n").unwrap();
        assert_eq!(cpus, 4);
        assert_eq!(estimate("1.10 4.00 8.00 1/123 45", cpus), Some(28));
        assert_eq!(estimate("0.00 4.00 8.00", cpus), Some(0));
        assert_eq!(estimate("7.20 0.00 0.00", cpus), Some(100));
        assert_eq!(estimate("NaN", cpus), None);
        assert_eq!(estimate("1.00", 0), None);
        assert_eq!(online_cpu_count("4-1\n"), None);
    }
}
