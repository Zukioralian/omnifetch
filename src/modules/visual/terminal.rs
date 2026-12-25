use crate::utils::env_trimmed_str;
use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let term = env_trimmed_str(c"TERM_PROGRAM")
        .map(str::to_owned)
        .or_else(|| env_trimmed_str(c"KITTY_PID").map(|_| "kitty".to_string()))
        .or_else(|| env_trimmed_str(c"KONSOLE_VERSION").map(|_| "konsole".to_string()))
        .or_else(|| {
            env_trimmed_str(c"ALACRITTY_SOCKET")
                .or_else(|| env_trimmed_str(c"ALACRITTY_LOG"))
                .map(|_| "alacritty".to_string())
        })
        .or_else(|| env_trimmed_str(c"WT_SESSION").map(|_| "Windows Terminal".to_string()))
        .or_else(|| env_trimmed_str(c"TERMINAL").map(str::to_owned))
        .or_else(|| env_trimmed_str(c"TERM").map(str::to_owned))
        .or_else(|| env_trimmed_str(c"SSH_TTY").map(|_| "ssh".to_string()))
        .unwrap_or_else(|| "terminal".to_string());
    Some((term, HashMap::new()))
}
