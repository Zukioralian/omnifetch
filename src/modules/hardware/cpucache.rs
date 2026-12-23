use std::collections::{HashMap, HashSet};

fn format_kib(kib: u64) -> String {
    if kib >= 1024 && kib.is_multiple_of(1024) {
        format!("{}M", kib / 1024)
    } else {
        format!("{}K", kib)
    }
}

fn parse_size_kib(s: &str) -> Option<u64> {
    let s = s.trim();
    if let Some(num) = s.strip_suffix('K') {
        num.trim().parse::<u64>().ok()
    } else if let Some(num) = s.strip_suffix('M') {
        num.trim().parse::<u64>().ok().map(|v| v * 1024)
    } else if let Some(num) = s.strip_suffix('G') {
        num.trim().parse::<u64>().ok().map(|v| v * 1024 * 1024)
    } else {
        s.parse::<u64>().ok().map(|v| v / 1024)
    }
}

#[cfg(target_arch = "x86_64")]
fn collect_cpuid() -> Option<(String, HashMap<String, String>)> {
    let (max_leaf, ..) = crate::utils::cpuid(0, 0);
    if max_leaf < 4 {
        return None;
    }

    let mut l1d = 0u64;
    let mut l1i = 0u64;
    let mut l2 = 0u64;
    let mut l3 = 0u64;

    for sub_leaf in 0..16 {
        let (eax, ebx, ecx, _) = crate::utils::cpuid(4, sub_leaf);
        let cache_type = eax & 0x1f;
        if cache_type == 0 {
            break;
        }
        let level = (eax >> 5) & 7;
        let line_size = u64::from(ebx & 0xfff) + 1;
        let partitions = u64::from((ebx >> 12) & 0x3ff) + 1;
        let ways = u64::from(ebx >> 22) + 1;
        let sets = u64::from(ecx) + 1;
        let kib = ways * partitions * line_size * sets / 1024;
        if kib == 0 {
            continue;
        }

        match (level, cache_type) {
            (1, 1) => l1d = l1d.max(kib),
            (1, 2) => l1i = l1i.max(kib),
            (2, _) => l2 = l2.max(kib),
            (3, _) => l3 = l3.max(kib),
            _ => {}
        }
    }

    if l1d == 0 && l1i == 0 && l2 == 0 && l3 == 0 {
        return None;
    }

    let mut parts = Vec::new();
    let mut raw = HashMap::with_capacity(3);
    if l1d > 0 || l1i > 0 {
        let l1 = format_kib(l1d + l1i);
        parts.push(format!("L1: {}", l1));
        raw.insert("l1".to_string(), l1);
    }
    if l2 > 0 {
        let l2 = format_kib(l2);
        parts.push(format!("L2: {}", l2));
        raw.insert("l2".to_string(), l2);
    }
    if l3 > 0 {
        let l3 = format_kib(l3);
        parts.push(format!("L3: {}", l3));
        raw.insert("l3".to_string(), l3);
    }

    Some((parts.join(", "), raw))
}

/// Add one cache instance to `totals`, deduplicated by
/// `(level, type, shared_cpu_list)`: the same physical cache shows up
/// under every CPU that shares it, but must be counted once.
///
/// `read_size` is only called for a cache not seen yet, so duplicates
/// skip the `size` sysfs read entirely. The key is inserted only after
/// a valid non-zero size, so a failed/zero first read does not poison
/// the key and can be retried from another CPU sharing the cache.
#[inline]
fn add_cache(
    seen: &mut HashSet<(u8, String, String)>,
    totals: &mut [u64; 4],
    level: u8,
    ctype: String,
    shared: String,
    read_size: impl FnOnce() -> u64,
) {
    let key = (level, ctype, shared);
    if seen.contains(&key) {
        return;
    }
    let size_kib = read_size();
    if size_kib == 0 {
        return;
    }
    seen.insert(key);
    totals[level as usize] += size_kib;
}

fn collect_sysfs() -> Option<(String, HashMap<String, String>)> {
    let mut seen: HashSet<(u8, String, String)> = HashSet::new();
    let mut totals: [u64; 4] = [0; 4];
    let mut line = [0u8; 256];
    let read_at = |dirfd: i32, name: &[u8], suffix: &[u8], line: &mut [u8; 256]| {
        crate::utils::read_line_at(dirfd, name, suffix, line)
            .map(|n| String::from_utf8_lossy(&line[..n]).into_owned())
    };

    // Nested scans: cpu<N>/cache/index<M>/{level,type,shared_cpu_list,size}
    let opened = crate::utils::scan_dir(c"/sys/devices/system/cpu", |cpu_name, cpu_fd| {
        if !cpu_name.starts_with(b"cpu") || !cpu_name[3..].iter().all(|b| b.is_ascii_digit()) {
            return;
        }
        let mut cache_path = Vec::with_capacity(cpu_name.len() + 6);
        cache_path.extend_from_slice(cpu_name);
        cache_path.extend_from_slice(b"/cache");
        crate::utils::scan_dir_at(cpu_fd, &cache_path, |idx_name, cache_fd| {
            if !idx_name.starts_with(b"index") {
                return;
            }
            let level = read_at(cache_fd, idx_name, b"/level", &mut line)
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(0);
            if level == 0 || level > 3 {
                return;
            }
            let ctype = read_at(cache_fd, idx_name, b"/type", &mut line).unwrap_or_default();
            let shared = read_at(cache_fd, idx_name, b"/shared_cpu_list", &mut line)
                .unwrap_or_else(|| String::from_utf8_lossy(cpu_name).into_owned());
            // `size` is read inside add_cache, after the seen check:
            // duplicates of an already-counted cache never touch it.
            add_cache(&mut seen, &mut totals, level, ctype, shared, || {
                read_at(cache_fd, idx_name, b"/size", &mut line)
                    .and_then(|s| parse_size_kib(&s))
                    .unwrap_or(0)
            });
        });
    });
    if !opened {
        return None;
    }

    let mut parts = Vec::new();
    let mut raw = HashMap::with_capacity(3);
    for (lvl, &total) in totals.iter().enumerate().skip(1).take(3) {
        if total > 0 {
            let formatted = format_kib(total);
            parts.push(format!("L{}: {}", lvl, formatted));
            raw.insert(format!("l{}", lvl), formatted);
        }
    }

    if parts.is_empty() {
        None
    } else {
        Some((parts.join(", "), raw))
    }
}

/// Count CPUs in a sysfs CPU list such as `0-3,5,7-8`.
fn cpu_list_count(list: &str) -> Option<u64> {
    let mut total = 0u64;
    for part in list.trim().split(',') {
        if part.is_empty() {
            return None;
        }
        match part.split_once('-') {
            Some((lo, hi)) => {
                let lo: u64 = lo.trim().parse().ok()?;
                let hi: u64 = hi.trim().parse().ok()?;
                total += hi.checked_sub(lo)? + 1;
            }
            None => {
                part.trim().parse::<u64>().ok()?;
                total += 1;
            }
        }
    }
    (total > 0).then_some(total)
}

/// AMD deterministic cache parameters live in CPUID leaf 0x8000_001D (same
/// encoding as Intel leaf 4, which returns zeroes on AMD and used to drop
/// this module into a full sysfs scan of every CPU). Leaf sizes are per
/// sharing domain; the sysfs path reports totals across domains, so scale
/// by online / shared_cpu_list from cpu0 only (9 small files instead of
/// 4 per index per CPU). Any inconsistency falls back to the sysfs scan.
#[cfg(target_arch = "x86_64")]
fn collect_cpuid_amd() -> Option<(String, HashMap<String, String>)> {
    let (max_ext, ..) = crate::utils::cpuid(0x8000_0000, 0);
    if max_ext < 0x8000_001d {
        return None;
    }
    // Topology extensions bit: leaf 0x8000_001D is only defined with it.
    let (_, _, ecx, _) = crate::utils::cpuid(0x8000_0001, 0);
    if ecx & (1 << 22) == 0 {
        return None;
    }

    let mut per_domain: [u64; 4] = [0; 4];
    for sub_leaf in 0..16 {
        let (eax, ebx, ecx, _) = crate::utils::cpuid(0x8000_001d, sub_leaf);
        let cache_type = eax & 0x1f;
        if cache_type == 0 {
            break;
        }
        let level = ((eax >> 5) & 7) as usize;
        if !(1..=3).contains(&level) {
            continue;
        }
        let line_size = u64::from(ebx & 0xfff) + 1;
        let partitions = u64::from((ebx >> 12) & 0x3ff) + 1;
        let ways = u64::from(ebx >> 22) + 1;
        let sets = u64::from(ecx) + 1;
        per_domain[level] += ways * partitions * line_size * sets / 1024;
    }
    if per_domain[1..].iter().all(|&kib| kib == 0) {
        return None;
    }

    // Shared cpu/online snapshot with cpuusage.
    let online = cpu_list_count(std::str::from_utf8(crate::utils::cpu_online_bytes()?).ok()?)?;
    let mut shared: [u64; 4] = [0; 4];
    let mut scan_failed = false;
    let mut line = [0u8; 256];
    let opened =
        crate::utils::scan_dir_while(c"/sys/devices/system/cpu/cpu0/cache", |name, dirfd| {
            if !name.starts_with(b"index") {
                return true;
            }
            let level = crate::utils::read_line_at(dirfd, name, b"/level", &mut line)
                .and_then(|n| std::str::from_utf8(&line[..n]).ok()?.parse::<usize>().ok());
            let Some(level) = level else {
                scan_failed = true;
                return false;
            };
            if !(1..=3).contains(&level) || per_domain[level] == 0 {
                return true;
            }
            let count = crate::utils::read_line_at(dirfd, name, b"/shared_cpu_list", &mut line)
                .and_then(|n| cpu_list_count(std::str::from_utf8(&line[..n]).ok()?));
            let Some(count) = count else {
                scan_failed = true;
                return false;
            };
            if shared[level] != 0 && shared[level] != count {
                scan_failed = true;
                return false;
            }
            shared[level] = count;
            true
        });
    if !opened || scan_failed {
        return None;
    }

    let mut parts = Vec::new();
    let mut raw = HashMap::with_capacity(3);
    for level in 1..=3 {
        if per_domain[level] == 0 {
            continue;
        }
        if shared[level] == 0 || online % shared[level] != 0 {
            return None;
        }
        let formatted = format_kib(per_domain[level] * (online / shared[level]));
        parts.push(format!("L{}: {}", level, formatted));
        raw.insert(format!("l{}", level), formatted);
    }
    if parts.is_empty() {
        None
    } else {
        Some((parts.join(", "), raw))
    }
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    #[cfg(target_arch = "x86_64")]
    if let Some(res) = collect_cpuid().or_else(collect_cpuid_amd) {
        return Some(res);
    }

    collect_sysfs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn add(
        seen: &mut HashSet<(u8, String, String)>,
        totals: &mut [u64; 4],
        level: u8,
        ctype: &str,
        shared: &str,
        size_kib: u64,
        reads: &Cell<u32>,
    ) {
        add_cache(
            seen,
            totals,
            level,
            ctype.to_string(),
            shared.to_string(),
            || {
                reads.set(reads.get() + 1);
                size_kib
            },
        );
    }

    #[test]
    fn duplicate_cache_skips_size_read_and_counts_once() {
        let mut seen = HashSet::new();
        let mut totals = [0u64; 4];
        let reads = Cell::new(0);
        // Same L3 shared by cpu0..cpu3: size read once, counted once,
        // even if a later duplicate would report a different size.
        for size in [8192, 8192, 4096, 8192] {
            add(&mut seen, &mut totals, 3, "Unified", "0-3", size, &reads);
        }
        assert_eq!(reads.get(), 1);
        assert_eq!(totals[3], 8192);
    }

    #[test]
    fn zero_size_does_not_poison_key() {
        let mut seen = HashSet::new();
        let mut totals = [0u64; 4];
        let reads = Cell::new(0);
        // Failed/zero first read: the key stays unseen, so the same
        // cache from another CPU is retried and then counted.
        add(&mut seen, &mut totals, 2, "Unified", "0-1", 0, &reads);
        add(&mut seen, &mut totals, 2, "Unified", "0-1", 1024, &reads);
        // Now it is seen: no further reads or counting.
        add(&mut seen, &mut totals, 2, "Unified", "0-1", 1024, &reads);
        assert_eq!(reads.get(), 2);
        assert_eq!(totals[2], 1024);
    }

    #[test]
    fn distinct_caches_all_count() {
        let mut seen = HashSet::new();
        let mut totals = [0u64; 4];
        let reads = Cell::new(0);
        // Differing in any key component means a different cache.
        add(&mut seen, &mut totals, 1, "Data", "0", 32, &reads);
        add(&mut seen, &mut totals, 1, "Instruction", "0", 32, &reads);
        add(&mut seen, &mut totals, 1, "Data", "1", 32, &reads);
        add(&mut seen, &mut totals, 2, "Unified", "0-1", 1024, &reads);
        add(&mut seen, &mut totals, 2, "Unified", "2-3", 1024, &reads);
        assert_eq!(reads.get(), 5);
        assert_eq!(totals, [0, 96, 2048, 0]);
    }
}
