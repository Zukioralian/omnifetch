use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let uid = unsafe { libc::getuid() };
    // getenv bytes; invalid UTF-8 is treated as unset, as env::var did.
    let xdg_runtime = crate::utils::env_bytes(c"XDG_RUNTIME_DIR")
        .filter(|s| !s.is_empty() && std::str::from_utf8(s).is_ok());

    // Candidate socket paths, deduplicated before stat: when
    // XDG_RUNTIME_DIR is /run/user/<uid> (the usual case) the first
    // two candidates are the same path.
    let mut uid_buf = [0u8; 24];
    let uid_s = crate::utils::u64_to_ascii(uid as u64, &mut uid_buf).to_owned();
    let run_user = format!("/run/user/{}", uid_s);

    let exists_any = |candidates: &[Vec<u8>]| -> bool {
        let mut seen: Vec<&[u8]> = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            if seen.contains(&candidate.as_slice()) {
                continue;
            }
            seen.push(candidate);
            if crate::utils::exists_bytes(candidate) {
                return true;
            }
        }
        false
    };
    let join = |base: &[u8], rel: &[u8]| -> Vec<u8> {
        let mut path = base.to_vec();
        if !path.ends_with(b"/") {
            path.push(b'/');
        }
        path.extend_from_slice(rel);
        path
    };

    let mut pipewire_candidates: Vec<Vec<u8>> = Vec::with_capacity(4);
    if let Some(dir) = xdg_runtime {
        pipewire_candidates.push(join(dir, b"pipewire-0"));
    }
    pipewire_candidates.push(join(run_user.as_bytes(), b"pipewire-0"));
    pipewire_candidates.push(b"/run/pipewire-0".to_vec());
    pipewire_candidates.push(b"/run/pipewire/pipewire-0".to_vec());
    if exists_any(&pipewire_candidates) {
        return Some(("PipeWire".into(), HashMap::new()));
    }

    let pulse_env = crate::utils::env_bytes(c"PULSE_SERVER")
        .is_some_and(|s| !s.is_empty() && std::str::from_utf8(s).is_ok());
    let mut pulse_candidates: Vec<Vec<u8>> = Vec::with_capacity(2);
    if let Some(dir) = xdg_runtime {
        pulse_candidates.push(join(dir, b"pulse/native"));
    }
    pulse_candidates.push(join(run_user.as_bytes(), b"pulse/native"));
    if pulse_env || exists_any(&pulse_candidates) {
        Some(("PulseAudio".into(), HashMap::new()))
    } else {
        None
    }
}
