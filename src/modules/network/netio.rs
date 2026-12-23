use crate::utils::{self, read_small_file};
use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut buf = [0u8; 4096];
    let bytes = read_small_file(c"/proc/net/dev", &mut buf)?;
    let content = std::str::from_utf8(bytes).ok()?;
    let mut total_rx = 0u64;
    let mut total_tx = 0u64;

    for line in content.lines() {
        if let Some((iface, data)) = line.split_once(':') {
            let iface = iface.trim();
            if iface == "lo" {
                continue;
            }
            let mut it = data.split_ascii_whitespace();
            let (Some(rx_s), Some(tx_s)) = (it.next(), it.nth(7)) else {
                continue;
            };
            let rx = rx_s.parse::<u64>().unwrap_or(0);
            let tx = tx_s.parse::<u64>().unwrap_or(0);
            if rx == 0 && tx == 0 {
                continue;
            }
            // Shared operstate snapshot with netadapter.
            let state = crate::utils::net_ifaces()
                .iter()
                .find(|entry| entry.name == iface)
                .and_then(|entry| entry.operstate())
                .unwrap_or_default();
            if !state.trim().starts_with('u') {
                continue;
            }
            total_rx += rx;
            total_tx += tx;
        }
    }

    if total_rx > 0 || total_tx > 0 {
        let rx_fmt = utils::format_bytes(total_rx);
        let tx_fmt = utils::format_bytes(total_tx);
        let mut display = String::with_capacity(rx_fmt.len() + tx_fmt.len() + 10);
        display.push_str("RX: ");
        display.push_str(&rx_fmt);
        display.push_str(" | TX: ");
        display.push_str(&tx_fmt);
        let mut vars = HashMap::with_capacity(3);
        vars.insert("rx".into(), rx_fmt);
        vars.insert("tx".into(), tx_fmt);
        vars.insert("total".into(), utils::format_bytes(total_rx + total_tx));
        Some((display, vars))
    } else {
        None
    }
}
