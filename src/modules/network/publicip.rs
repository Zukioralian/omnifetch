use super::raw_net::{dns_query_a_servers, http_get_ipv4, resolve_ipv4_deadline};
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

/// Default deadline for the plain `collect()` contract; the SWR
/// paths in main pass an explicit deadline instead.
#[allow(dead_code)]
const DEFAULT_TIMEOUT_MS: u64 = 150;
const OPENDNS_SERVERS: [Ipv4Addr; 2] = [
    Ipv4Addr::new(208, 67, 222, 222),
    Ipv4Addr::new(208, 67, 220, 220),
];

pub fn collect_with_deadline(
    primary_host: &str,
    fallback_host: &str,
    deadline: Instant,
) -> Option<(String, HashMap<String, String>)> {
    let ip_str = if primary_host.contains("opendns") {
        dns_query_a_servers(primary_host, &OPENDNS_SERVERS, deadline)
            .map(|ip| ip.to_string())
            .or_else(|| {
                let host_ip = resolve_ipv4_deadline(fallback_host, deadline)?;
                http_get_ipv4(host_ip, 80, fallback_host, "/", deadline)
            })
    } else {
        resolve_ipv4_deadline(primary_host, deadline)
            .and_then(|host_ip| http_get_ipv4(host_ip, 80, primary_host, "/", deadline))
            .or_else(|| {
                let host_ip = resolve_ipv4_deadline(fallback_host, deadline)?;
                http_get_ipv4(host_ip, 80, fallback_host, "/", deadline)
            })
    }?;

    let mut vars = HashMap::with_capacity(1);
    vars.insert("ip".into(), ip_str.clone());
    Some((ip_str, vars))
}

#[allow(dead_code)]
pub fn collect() -> Option<(String, HashMap<String, String>)> {
    collect_with_deadline(
        "myip.opendns.com",
        "icanhazip.com",
        Instant::now() + Duration::from_millis(DEFAULT_TIMEOUT_MS),
    )
}
