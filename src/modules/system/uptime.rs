use crate::utils;
use std::collections::HashMap;

/// Boot instant as Unix epoch seconds: `CLOCK_REALTIME` minus
/// `CLOCK_BOOTTIME`, both vDSO (no syscall, no file reads). The
/// difference is stable across suspend, since both clocks include
/// it. `None` when the clocks cannot be read.
fn boot_epoch_secs() -> Option<i64> {
    let mut realtime = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let mut boottime = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let ok = unsafe {
        libc::clock_gettime(libc::CLOCK_REALTIME, &mut realtime) == 0
            && libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut boottime) == 0
    };
    if ok {
        // Round to the nearest second: the nanosecond parts of the
        // two reads differ by the (tiny) gap between them.
        let diff_ns = (realtime.tv_sec as i128 - boottime.tv_sec as i128) * 1_000_000_000
            + (realtime.tv_nsec as i128 - boottime.tv_nsec as i128);
        Some(((diff_ns + 500_000_000) / 1_000_000_000) as i64)
    } else {
        None
    }
}

/// Civil date from days since 1970-01-01 (Howard Hinnant's
/// algorithm), exact for negative day counts too.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if month <= 2 { y + 1 } else { y }, month, day)
}

/// `{boot_time}`: ISO 8601 in UTC, e.g. `2026-12-13T08:20:00Z`.
/// UTC on purpose: local time would need `localtime_r`, whose
/// first call reads the tzdata files (`/etc/localtime`) — and
/// uptime is a default module, so that would tax every default
/// run for a variable most templates never print. Pure arithmetic
/// costs nothing and is unambiguous; templates that want local
/// wall-clock can use the `datetime` module / date filters.
fn format_boot_time(epoch_secs: i64) -> String {
    let days = epoch_secs.div_euclid(86400);
    let secs = epoch_secs.rem_euclid(86400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let secs = utils::get_uptime()?;
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    let s = secs % 60;

    let mut b1 = [0u8; 24];
    let mut b2 = [0u8; 24];
    let mut b3 = [0u8; 24];
    let mut b4 = [0u8; 24];
    let mut b5 = [0u8; 24];

    let days_s = utils::u64_to_ascii(days, &mut b1);
    let hours_s = utils::u64_to_ascii(hours, &mut b2);
    let mins_s = utils::u64_to_ascii(mins, &mut b3);
    let secs_s = utils::u64_to_ascii(s, &mut b4);
    let total_s = utils::u64_to_ascii(secs, &mut b5);

    let mut display = String::with_capacity(24);
    if days > 0 {
        display.push_str(days_s);
        display.push_str("d ");
        display.push_str(hours_s);
        display.push_str("h ");
        display.push_str(mins_s);
        display.push('m');
    } else if hours > 0 {
        display.push_str(hours_s);
        display.push_str("h ");
        display.push_str(mins_s);
        display.push('m');
    } else {
        display.push_str(mins_s);
        display.push_str("m ");
        display.push_str(secs_s);
        display.push('s');
    }

    if !crate::modules::collect_needs_vars() {
        return Some((display, HashMap::new()));
    }

    // Component variables: {days} unbounded, {hours} 0-23,
    // {minutes} 0-59, {seconds} 0-59 (plus the historical short
    // aliases {d}/{h}/{mins}/{m}/{secs}/{s}).
    let mut vars = HashMap::with_capacity(13);
    vars.insert("uptime".into(), display.clone());
    vars.insert("days".into(), days_s.to_owned());
    vars.insert("d".into(), days_s.to_owned());
    vars.insert("hours".into(), hours_s.to_owned());
    vars.insert("h".into(), hours_s.to_owned());
    vars.insert("minutes".into(), mins_s.to_owned());
    vars.insert("mins".into(), mins_s.to_owned());
    vars.insert("m".into(), mins_s.to_owned());
    vars.insert("seconds".into(), secs_s.to_owned());
    vars.insert("secs".into(), secs_s.to_owned());
    vars.insert("s".into(), secs_s.to_owned());
    vars.insert("total_secs".into(), total_s.to_owned());
    if let Some(boot) = boot_epoch_secs() {
        vars.insert("boot_time".into(), format_boot_time(boot));
    }

    Some((display, vars))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boot_time_formats_known_epochs() {
        assert_eq!(format_boot_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_boot_time(1_700_000_000), "2023-11-14T22:13:20Z");
        // Leap day, and the day after a non-leap February.
        assert_eq!(format_boot_time(1_709_164_800), "2024-02-29T00:00:00Z");
        assert_eq!(format_boot_time(1_677_628_800), "2023-03-01T00:00:00Z");
        // Before the epoch (clock set back): still exact.
        assert_eq!(format_boot_time(-1), "1969-12-31T23:59:59Z");
    }

    #[test]
    fn collect_exposes_components_and_boot_time() {
        let (_, vars) = collect().expect("uptime on Linux");
        let total: u64 = vars["total_secs"].parse().unwrap();
        let days: u64 = vars["days"].parse().unwrap();
        let hours: u64 = vars["hours"].parse().unwrap();
        let minutes: u64 = vars["minutes"].parse().unwrap();
        let seconds: u64 = vars["seconds"].parse().unwrap();
        assert!(hours < 24 && minutes < 60 && seconds < 60);
        assert_eq!(days * 86400 + hours * 3600 + minutes * 60 + seconds, total);
        assert_eq!(vars["minutes"], vars["mins"]);
        assert_eq!(vars["seconds"], vars["secs"]);
        let boot = &vars["boot_time"];
        assert_eq!(boot.len(), 20, "{boot}");
        assert!(boot.ends_with('Z') && boot.as_bytes()[10] == b'T', "{boot}");
    }
}
