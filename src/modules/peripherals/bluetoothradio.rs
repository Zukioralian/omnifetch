use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Shared /sys/class/bluetooth scan with bluetooth.
    for name in crate::utils::bluetooth_names() {
        if !name.contains(':') {
            let mut vars = HashMap::with_capacity(1);
            vars.insert("bluetoothradio".into(), name.clone());
            return Some((name.clone(), vars));
        }
    }
    None
}
