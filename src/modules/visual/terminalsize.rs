use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    unsafe {
        let mut ws: libc::winsize = std::mem::zeroed();
        if libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) == 0 && ws.ws_col > 0 {
            Some((format!("{}x{}", ws.ws_col, ws.ws_row), HashMap::new()))
        } else {
            None
        }
    }
}
