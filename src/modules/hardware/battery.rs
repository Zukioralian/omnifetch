use std::collections::HashMap;

/// Seconds until empty (discharging) or full (charging) from a
/// capacity/rate pair in matching units: `energy_*`/`power_now`
/// (µWh/µW) or `charge_*`/`current_now` (µAh/µA). `rate` is signed
/// because some drivers report a negative `current_now` while
/// discharging; only its magnitude matters. `None` when the rate is
/// zero/absent, the remaining amount is not positive, or the result
/// is implausible (> 7 days: a trickle rate near full/empty would
/// otherwise print nonsense like `300h 0m`).
fn remaining_secs(charging: bool, now: u64, full: Option<u64>, rate: i64) -> Option<u64> {
    let rate = rate.unsigned_abs();
    if rate == 0 {
        return None;
    }
    let amount = if charging {
        full?.checked_sub(now)?
    } else {
        now
    };
    if amount == 0 {
        return None;
    }
    // amount / rate is hours; u128 keeps the scaling overflow-free
    // for any sysfs values.
    let secs = (amount as u128 * 3600 / rate as u128) as u64;
    (secs > 0 && secs <= 7 * 86400).then_some(secs)
}

/// Health as a percentage: `energy_full / energy_full_design` (or
/// the `charge_*` pair). Slightly over 100 is real on a new battery
/// (full above design) and is shown as-is; absurd values from
/// broken firmware are dropped.
fn health_pct(full: u64, design: u64) -> Option<f64> {
    if design == 0 || full == 0 {
        return None;
    }
    let pct = full as f64 * 100.0 / design as f64;
    (pct <= 150.0).then_some(pct)
}

/// `2h 15m` / `1d 3h` / `45m` / `<1m`, rounded to the nearest
/// minute (the raw seconds ride along in `{time_remaining_secs}`).
fn format_remaining(secs: u64) -> String {
    let total_mins = (secs + 30) / 60;
    if total_mins == 0 {
        return "<1m".into();
    }
    let (days, hours, mins) = (total_mins / 1440, (total_mins % 1440) / 60, total_mins % 60);
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

/// Health for display and `{health_pct}`: one decimal, trailing
/// `.0` trimmed (`91.4`, `100`).
fn format_health(pct: f64) -> String {
    let text = format!("{pct:.1}");
    text.strip_suffix(".0").map(str::to_string).unwrap_or(text)
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Shared power_supply snapshot with poweradapter (scan + type);
    // the remaining attributes are read relative to the snapshot dirfd.
    let dirfd = crate::utils::power_supply_dirfd();
    let mut displays = Vec::new();
    let mut vars = HashMap::with_capacity(16);
    let mut line = [0u8; 128];
    let read = |name: &[u8], suffix: &[u8], line: &mut [u8; 128]| -> Option<String> {
        crate::utils::read_line_at(dirfd, name, suffix, line)
            .map(|n| String::from_utf8_lossy(&line[..n]).into_owned())
    };

    for entry in crate::utils::power_supplies() {
        let name = entry.name.as_bytes();
        if entry.kind.trim() != "Battery" {
            continue;
        }
        if let Some(present) = read(name, b"/present", &mut line)
            && present.trim() == "0"
        {
            continue;
        }
        if let Some(scope) = read(name, b"/scope", &mut line)
            && scope.trim().eq_ignore_ascii_case("Device")
        {
            continue;
        }
        let capacity = match read(name, b"/capacity", &mut line) {
            Some(c) if !c.trim().is_empty() => c.trim().to_string(),
            _ => continue,
        };
        let status = read(name, b"/status", &mut line)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Unknown".into());
        let charging = status.eq_ignore_ascii_case("charging");
        let discharging = status.eq_ignore_ascii_case("discharging");
        let first = vars.is_empty();

        // Energy pair first (µWh); charge pair (µAh) is the fallback
        // for drivers that expose only that. Extra attributes are
        // read only when a battery exists and only as far as the
        // data forces us: no battery, no reads beyond the snapshot.
        let read_u64 = |suffix: &[u8], line: &mut [u8; 128]| -> Option<u64> {
            read(name, suffix, line).and_then(|v| v.trim().parse::<u64>().ok())
        };
        let read_i64 = |suffix: &[u8], line: &mut [u8; 128]| -> Option<i64> {
            read(name, suffix, line).and_then(|v| v.trim().parse::<i64>().ok())
        };
        let energy_now = read_u64(b"/energy_now", &mut line);
        let energy_full = read_u64(b"/energy_full", &mut line);
        let mut charge_now = None;
        let mut charge_full = None;

        // Health: full vs design, energy pair preferred, charge
        // pair as fallback when either energy value is missing.
        let health = energy_full
            .and_then(|full| {
                read_u64(b"/energy_full_design", &mut line)
                    .and_then(|design| health_pct(full, design))
            })
            .or_else(|| {
                charge_full = read_u64(b"/charge_full", &mut line);
                charge_full.and_then(|full| {
                    read_u64(b"/charge_full_design", &mut line)
                        .and_then(|design| health_pct(full, design))
                })
            });

        // Time remaining: only while actually charging/discharging
        // (Full / Not charging / Unknown have no meaningful rate).
        let remaining = if charging || discharging {
            let from_energy = match energy_now {
                Some(now) => read_i64(b"/power_now", &mut line)
                    .and_then(|rate| remaining_secs(charging, now, energy_full, rate)),
                None => None,
            };
            from_energy.or_else(|| {
                if charge_now.is_none() {
                    charge_now = read_u64(b"/charge_now", &mut line);
                }
                if charge_full.is_none() && charging {
                    charge_full = read_u64(b"/charge_full", &mut line);
                }
                match charge_now {
                    Some(now) => read_i64(b"/current_now", &mut line)
                        .and_then(|rate| remaining_secs(charging, now, charge_full, rate)),
                    None => None,
                }
            })
        } else {
            None
        };

        // Default display gains the extras only when the hardware
        // reports them: `87% [Discharging] (2h 15m left, health 91.4%)`.
        let mut display = format!("{}% [{}]", capacity, status);
        let mut extras: Vec<String> = Vec::new();
        if let Some(secs) = remaining {
            extras.push(format!(
                "{} {}",
                format_remaining(secs),
                if charging { "to full" } else { "left" }
            ));
        }
        if let Some(pct) = health {
            extras.push(format!("health {}%", format_health(pct)));
        }
        if !extras.is_empty() {
            display.push_str(" (");
            display.push_str(&extras.join(", "));
            display.push(')');
        }
        displays.push(display);

        if first {
            vars.insert("p".into(), capacity.clone());
            vars.insert("pct".into(), capacity);
            vars.insert("status".into(), format!(" ({})", status));
            vars.insert("s".into(), status.clone());
            vars.insert("raw_status".into(), status.to_lowercase());
            let full = status.eq_ignore_ascii_case("full");
            vars.insert("charging".into(), (charging || full).to_string());
            vars.insert("discharging".into(), discharging.to_string());

            if let Some(cycles) = read(name, b"/cycle_count", &mut line)
                && !cycles.trim().is_empty()
            {
                vars.insert("cycle_count".into(), cycles.trim().to_string());
            }
            if let Some(temp_raw) =
                read(name, b"/temp", &mut line).and_then(|v| v.trim().parse::<i64>().ok())
            {
                vars.insert("temp".into(), format!("{:.1}°C", temp_raw as f64 / 10.0));
            }
            if let Some(secs) = remaining {
                vars.insert("time_remaining".into(), format_remaining(secs));
                vars.insert("time_remaining_secs".into(), secs.to_string());
            }
            if let Some(pct) = health {
                vars.insert("health_pct".into(), format_health(pct));
            }

            match (energy_now, energy_full) {
                (Some(now), Some(full)) if full > 0 => {
                    vars.insert("energy_now".into(), now.to_string());
                    vars.insert("energy_full".into(), full.to_string());
                    vars.insert("wh".into(), format!("{:.1} Wh", now as f64 / 1_000_000.0));
                    vars.insert(
                        "watthours".into(),
                        format!("{:.1}", now as f64 / 1_000_000.0),
                    );
                }
                _ => {
                    if charge_now.is_none() {
                        charge_now = read_u64(b"/charge_now", &mut line);
                    }
                    let voltage_now = read_u64(b"/voltage_now", &mut line);
                    if let (Some(charge), Some(volt)) = (charge_now, voltage_now) {
                        let wh = charge as f64 * volt as f64 / 1_000_000_000_000.0;
                        vars.insert("wh".into(), format!("{:.1} Wh", wh));
                        vars.insert("watthours".into(), format!("{:.1}", wh));
                    }
                }
            }
        }
    }

    if displays.is_empty() {
        None
    } else {
        Some((displays.join(", "), vars))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remaining_from_energy_and_charge_pairs() {
        // Discharging: 30 Wh at 10 W = 3 h.
        assert_eq!(
            remaining_secs(false, 30_000_000, Some(50_000_000), 10_000_000),
            Some(3 * 3600)
        );
        // Charging: 20 Wh to go at 10 W = 2 h.
        assert_eq!(
            remaining_secs(true, 30_000_000, Some(50_000_000), 10_000_000),
            Some(2 * 3600)
        );
        // Charge pair, negative current while discharging:
        // 3000 mAh at 1000 mA = 3 h.
        assert_eq!(
            remaining_secs(false, 3_000_000, None, -1_000_000),
            Some(3 * 3600)
        );
    }

    #[test]
    fn remaining_rejects_missing_or_implausible_data() {
        assert_eq!(remaining_secs(false, 30_000_000, None, 0), None);
        assert_eq!(remaining_secs(false, 0, None, 10_000_000), None);
        // Charging without a full value, or already at/over full.
        assert_eq!(remaining_secs(true, 30_000_000, None, 10_000_000), None);
        assert_eq!(
            remaining_secs(true, 50_000_000, Some(50_000_000), 10_000_000),
            None
        );
        // Trickle rate: 30 Wh at 0.1 W = 300 h, not credible.
        assert_eq!(remaining_secs(false, 30_000_000, None, 100_000), None);
    }

    #[test]
    fn health_from_full_over_design() {
        assert_eq!(health_pct(45_700_000, 50_000_000), Some(91.4));
        assert_eq!(health_pct(50_000_000, 50_000_000), Some(100.0));
        // New battery above design is shown as-is.
        assert_eq!(health_pct(51_000_000, 50_000_000), Some(102.0));
        assert_eq!(health_pct(45_000_000, 0), None);
        assert_eq!(health_pct(0, 50_000_000), None);
        assert_eq!(health_pct(100_000_000, 50_000_000), None);
        assert_eq!(format_health(91.4), "91.4");
        assert_eq!(format_health(100.0), "100");
    }

    #[test]
    fn remaining_formats_like_a_human() {
        assert_eq!(format_remaining(2 * 3600 + 15 * 60), "2h 15m");
        assert_eq!(format_remaining(45 * 60), "45m");
        assert_eq!(format_remaining(26 * 3600), "1d 2h");
        assert_eq!(format_remaining(20), "<1m");
        // Rounds to the nearest minute.
        assert_eq!(format_remaining(2 * 3600 + 14 * 60 + 40), "2h 15m");
    }
}
