use std::collections::HashMap;

fn format_temp(raw_millic: f64) -> Option<(String, HashMap<String, String>)> {
    let c_f = raw_millic / 1000.0;
    if !(-50.0..=150.0).contains(&c_f) {
        return None;
    }
    let c = c_f.round() as i64;
    let f = ((c as f64 * 9.0 / 5.0) + 32.0).round() as i64;
    let display = format!("{}°C", c);
    let mut vars = HashMap::with_capacity(8);
    vars.insert("temp".into(), display.clone());
    vars.insert("t".into(), display.clone());
    vars.insert("celsius".into(), c.to_string());
    vars.insert("c".into(), c.to_string());
    vars.insert("fahrenheit".into(), f.to_string());
    vars.insert("f".into(), f.to_string());
    let color = if c < 60 {
        "\x1b[32m"
    } else if c <= 80 {
        "\x1b[33m"
    } else {
        "\x1b[31m"
    };
    vars.insert("color".into(), color.to_string());
    vars.insert("reset".into(), "\x1b[0m".to_string());
    Some((display, vars))
}

fn read_valid_temp_at(dirfd: i32, name: &[u8], suffix: &[u8]) -> Option<f64> {
    let mut buf = [0u8; 64];
    let n = crate::utils::read_line_at(dirfd, name, suffix, &mut buf)?;
    // Integer millidegrees first (bit-identical f64 result), float
    // strings still accepted via the fallback, as before.
    let raw: f64 = crate::utils::parse_i64_exact(&buf[..n])
        .map(|v| v as f64)
        .or_else(|| std::str::from_utf8(&buf[..n]).ok()?.parse().ok())?;
    let c = raw / 1000.0;
    if (-50.0..=150.0).contains(&c) && raw != 0.0 {
        Some(raw)
    } else {
        None
    }
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut result = None;
    let mut line = [0u8; 128];

    // 1. hwmon: coretemp, k10temp, fam15h_power, zenpower, cpu*
    // (shared hwmon snapshot with lm; names resolved lazily once)
    let hwmon_dirfd = crate::utils::hwmon_dirfd();
    for hwmon in crate::utils::hwmons() {
        let Some(name) = hwmon.sensor_name() else {
            continue;
        };
        let hwmon_name = name.as_bytes();
        let known = [
            b"coretemp".as_slice(),
            b"k10temp",
            b"fam15h_power",
            b"zenpower",
        ]
        .iter()
        .any(|k| hwmon_name.eq_ignore_ascii_case(k))
            || (hwmon_name.len() >= 3 && hwmon_name[..3].eq_ignore_ascii_case(b"cpu"));
        if known
            && let Some(raw) =
                read_valid_temp_at(hwmon_dirfd, hwmon.name.as_bytes(), b"/temp1_input").or_else(
                    || read_valid_temp_at(hwmon_dirfd, hwmon.name.as_bytes(), b"/temp2_input"),
                )
            && let Some(res) = format_temp(raw)
        {
            return Some(res);
        }
    }

    // 2. thermal_zone: cpu*, soc*, x86_pkg_temp
    crate::utils::scan_dir_while(c"/sys/class/thermal", |name, dirfd| {
        let Some(n) = crate::utils::read_line_at(dirfd, name, b"/type", &mut line) else {
            return true;
        };
        let tz = &line[..n];
        let known = (tz.len() >= 3
            && (tz[..3].eq_ignore_ascii_case(b"cpu") || tz[..3].eq_ignore_ascii_case(b"soc")))
            || tz.eq_ignore_ascii_case(b"x86_pkg_temp");
        if known
            && let Some(raw) = read_valid_temp_at(dirfd, name, b"/temp")
            && let Some(res) = format_temp(raw)
        {
            result = Some(res);
            return false;
        }
        true
    });
    if result.is_some() {
        return result;
    }

    // 3. platform cputemp.* fallback. The cputemp platform driver is
    // PowerPC-only (drivers/hwmon/cputemp.c), so on x86_64 this scan
    // of /sys/devices/platform can never match; skip it there.
    #[cfg(not(target_arch = "x86_64"))]
    crate::utils::scan_dir_while(c"/sys/devices/platform", |name, dirfd| {
        if name.starts_with(b"cputemp.") {
            if let Some(raw) = read_valid_temp_at(dirfd, name, b"/temp1_input") {
                if let Some(res) = format_temp(raw) {
                    result = Some(res);
                    return false;
                }
            }
        }
        true
    });

    result
}
