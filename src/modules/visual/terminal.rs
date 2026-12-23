use crate::utils::env_trimmed;
use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let term = env_trimmed(c"TERM_PROGRAM")
        .or_else(|| env_trimmed(c"KITTY_PID").map(|_| "kitty".to_string()))
        .or_else(|| env_trimmed(c"KONSOLE_VERSION").map(|_| "konsole".to_string()))
        .or_else(|| {
            env_trimmed(c"ALACRITTY_SOCKET")
                .or_else(|| env_trimmed(c"ALACRITTY_LOG"))
                .map(|_| "alacritty".to_string())
        })
        .or_else(|| env_trimmed(c"WT_SESSION").map(|_| "Windows Terminal".to_string()))
        .or_else(|| env_trimmed(c"TERMINAL"))
        .or_else(|| env_trimmed(c"TERM"))
        .or_else(|| env_trimmed(c"SSH_TTY").map(|_| "ssh".to_string()))
        .unwrap_or_else(|| "terminal".to_string());
    Some((term, HashMap::new()))
}
