use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    if !crate::utils::hwmon_dir_present() {
        return None;
    }
    let dirfd = crate::utils::hwmon_dirfd();
    let mut max_temp: Option<f64> = None;
    let mut fan_count = 0u32;
    let mut sensor_count = 0u32;
    let mut line = [0u8; 128];

    for hwmon in crate::utils::hwmons() {
        if let Some(n) = hwmon.sensor_name()
            && (matches!(
                n,
                "nvme"
                    | "amdgpu"
                    | "nouveau"
                    | "radeon"
                    | "i915"
                    | "xe"
                    | "iwlwifi_1"
                    | "r8169"
                    | "BAT0"
                    | "BAT1"
            ) || n.starts_with("iwlwifi")
                || n.starts_with("mt79")
                || n.starts_with("ath"))
        {
            continue;
        }
        // Nested scan of the hwmon directory via its dirfd: no PathBuf
        // per sensor file, values read relative to the sensor dir.
        crate::utils::scan_dir_at(dirfd, hwmon.name.as_bytes(), |fname, sensor_fd| {
            let is_temp = fname.starts_with(b"temp") && fname.ends_with(b"_input");
            let is_fan = !is_temp && fname.starts_with(b"fan") && fname.ends_with(b"_input");
            if !is_temp && !is_fan {
                return;
            }
            let Some(n) = crate::utils::read_line_at(sensor_fd, fname, b"", &mut line) else {
                return;
            };
            let raw = &line[..n];
            if is_temp {
                // Integer millidegrees parse first; the f64 fallback
                // preserves the old acceptance of float strings. For
                // integer input, i64 -> f64 -> /1000 is bit-identical
                // to parsing the decimal as f64 and dividing, so the
                // {:.0} half-even formatting is unchanged.
                let milli = crate::utils::parse_i64_exact(raw)
                    .map(|v| v as f64)
                    .or_else(|| std::str::from_utf8(raw).ok()?.parse::<f64>().ok());
                if let Some(raw_milli) = milli {
                    let c = raw_milli / 1000.0;
                    sensor_count += 1;
                    if max_temp.map(|m| c > m).unwrap_or(true) {
                        max_temp = Some(c);
                    }
                }
            } else if let Some(rpm) = crate::utils::parse_u64_exact(raw)
                && rpm > 0
            {
                fan_count += 1;
            }
        });
    }

    if max_temp.is_none() && fan_count == 0 {
        return None;
    }
    let mut vars = HashMap::with_capacity(4);
    let mut parts = Vec::new();
    if let Some(t) = max_temp {
        parts.push(format!("max {:.0}°C", t));
        let max = format!("{:.0}", t);
        vars.insert("maxc".into(), max.clone());
        vars.insert("max".into(), max);
    }
    if fan_count > 0 {
        parts.push(format!(
            "{} fan{}",
            fan_count,
            if fan_count == 1 { "" } else { "s" }
        ));
    }
    vars.insert("sensors".into(), sensor_count.to_string());
    vars.insert("fans".into(), fan_count.to_string());
    Some((parts.join(", "), vars))
}
