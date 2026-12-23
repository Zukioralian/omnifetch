use std::collections::HashMap;

// Honest WM/compositor detection without external commands or D-Bus.
//
// Cheap path first: a known desktop/session name in the environment
// (KDE -> KWin, GNOME -> Mutter, a bare WM session like i3/Hyprland,
// or a compositor socket variable) answers without touching /proc.
// Only when the environment is missing, generic, or ambiguous
// (LXQt, Deepin, a custom session) do we scan /proc/*/comm for a
// known WM process owned by this user, stopping at the first match.
// If neither source knows, the module is None (line omitted) rather
// than echoing the session name as if it were a WM — the old
// behaviour, which printed e.g. "KDE" or "ubuntu:GNOME".
//
// Trade-off: a known DE name is trusted even if the user replaced
// its WM (KWin swapped for i3 inside a Plasma session reports
// KWin). Proving otherwise would cost a /proc scan on every cold
// run; the positive result is cached for 300 s and absence for 60 s
// (see cache_ttl / negative_cache_ttl in main.rs), so the scan path
// is paid at most once a minute in a WM-less session.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Session {
    Wayland,
    X11,
}

impl Session {
    fn label(self) -> &'static str {
        match self {
            Session::Wayland => "Wayland",
            Session::X11 => "X11",
        }
    }
}

/// A WM display name; `dual` marks WMs that run on both Wayland and
/// X11 and therefore earn a session suffix. Single-protocol
/// compositors/WMs (Hyprland, i3, ...) get no suffix: it would be
/// noise, and fastfetch does the same.
struct Wm {
    name: &'static str,
    dual: bool,
}

const fn wm(name: &'static str) -> Wm {
    Wm { name, dual: false }
}
const fn dual(name: &'static str) -> Wm {
    Wm { name, dual: true }
}

fn format_wm(wm: Wm, session: Option<Session>) -> String {
    match (wm.dual, session) {
        (true, Some(session)) => format!("{} ({})", wm.name, session.label()),
        _ => wm.name.to_string(),
    }
}

/// Environment hints, borrowed so tests can fixture them.
#[derive(Default)]
struct EnvHints<'a> {
    current_desktop: Option<&'a str>,
    session_desktop: Option<&'a str>,
    desktop_session: Option<&'a str>,
    session_type: Option<&'a str>,
    wayland_display: bool,
    display: bool,
    hyprland: bool,
    sway: bool,
    niri: bool,
}

impl EnvHints<'_> {
    fn session(&self) -> Option<Session> {
        if let Some(kind) = self.session_type {
            match kind.trim().to_ascii_lowercase().as_str() {
                "wayland" => return Some(Session::Wayland),
                "x11" | "xorg" => return Some(Session::X11),
                _ => {}
            }
        }
        if self.wayland_display {
            Some(Session::Wayland)
        } else if self.display {
            Some(Session::X11)
        } else {
            None
        }
    }
}

/// Normalize a desktop/session token for table lookup: basename,
/// lowercase, separators dropped, session-flavour suffixes stripped
/// (`gnome-xorg` -> `gnome`, `plasmawayland` -> `plasma`).
fn normalize_token(raw: &str) -> String {
    let base = raw.rsplit('/').next().unwrap_or(raw).trim();
    let mut token: String = base
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | ' '))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    for suffix in ["wayland", "xorg", "x11", "session", "desktop"] {
        if token.len() > suffix.len() && token.ends_with(suffix) {
            token.truncate(token.len() - suffix.len());
            break;
        }
    }
    token
}

/// Known DE -> its WM, and bare-WM session names -> themselves.
/// Ambiguous desktops (LXQt: Openbox or KWin; Deepin: KWin fork or
/// Treeland) deliberately return None so the /proc scan decides.
fn wm_for_token(token: &str) -> Option<Wm> {
    Some(match token {
        "kde" | "plasma" | "kdeplasma" | "kwin" => dual("KWin"),
        "gnome" | "ubuntu" | "pop" | "mutter" => dual("Mutter"),
        "gnomeflashback" | "metacity" => wm("Metacity"),
        "xfce" | "xfwm4" => wm("Xfwm4"),
        "mate" | "marco" => wm("Marco"),
        "cinnamon" | "xcinnamon" | "muffin" => wm("Muffin"),
        "lxde" | "openbox" => wm("Openbox"),
        "pantheon" | "gala" => dual("Gala"),
        "budgie" => dual("Budgie"),
        "cosmic" | "cosmiccomp" => wm("cosmic-comp"),
        "enlightenment" => dual("Enlightenment"),
        "trinity" | "tde" | "twin" => wm("Twin"),
        "unity" | "compiz" => wm("Compiz"),
        "hyprland" => wm("Hyprland"),
        "sway" => wm("Sway"),
        "i3" => wm("i3"),
        "bspwm" => wm("bspwm"),
        "dwm" => wm("dwm"),
        "awesome" => wm("awesome"),
        "qtile" => dual("Qtile"),
        "labwc" => wm("labwc"),
        "river" => wm("river"),
        "wayfire" => wm("Wayfire"),
        "niri" => wm("niri"),
        "herbstluftwm" => wm("herbstluftwm"),
        "xmonad" => wm("xmonad"),
        "spectrwm" => wm("spectrwm"),
        "fluxbox" => wm("Fluxbox"),
        "icewm" => wm("IceWM"),
        "jwm" => wm("JWM"),
        "weston" => wm("Weston"),
        "cage" => wm("cage"),
        "dwl" => wm("dwl"),
        "hikari" => wm("hikari"),
        "miraclewm" => wm("miracle-wm"),
        "treeland" => wm("Treeland"),
        _ => return None,
    })
}

fn wm_from_env(env: &EnvHints) -> Option<Wm> {
    // Compositor socket variables are unambiguous even when the
    // desktop name is generic.
    if env.hyprland {
        return Some(wm("Hyprland"));
    }
    if env.sway {
        return Some(wm("Sway"));
    }
    if env.niri {
        return Some(wm("niri"));
    }
    // XDG_CURRENT_DESKTOP is a colon-separated preference list
    // ("ubuntu:GNOME", "KDE"); the first token we know wins, but an
    // ambiguous first token (LXQt) must not stop the search before
    // the /proc scan gets its say, so unknown tokens are skipped
    // here and only the scan can still answer.
    for source in [
        env.current_desktop,
        env.session_desktop,
        env.desktop_session,
    ] {
        let Some(source) = source else { continue };
        for raw in source.split(':') {
            if let Some(found) = wm_for_token(&normalize_token(raw)) {
                return Some(found);
            }
        }
    }
    None
}

/// Map a /proc/<pid>/comm name to a WM. `forced` is the session the
/// process name itself proves (kwin_wayland / kwin_x11).
fn wm_from_comm(comm: &str) -> Option<(Wm, Option<Session>)> {
    Some(match comm {
        "kwin_wayland" => (dual("KWin"), Some(Session::Wayland)),
        "kwin_x11" | "dde-kwin" => (dual("KWin"), Some(Session::X11)),
        "kwin" => (dual("KWin"), None),
        // GNOME's compositor lives inside gnome-shell; a bare mutter
        // process is the X11/standalone form.
        "gnome-shell" | "mutter" => (dual("Mutter"), None),
        "Hyprland" => (wm("Hyprland"), None),
        "sway" => (wm("Sway"), None),
        "i3" => (wm("i3"), None),
        "bspwm" => (wm("bspwm"), None),
        "dwm" => (wm("dwm"), None),
        "awesome" => (wm("awesome"), None),
        "qtile" => (dual("Qtile"), None),
        "openbox" => (wm("Openbox"), None),
        "xfwm4" => (wm("Xfwm4"), None),
        "marco" => (wm("Marco"), None),
        "muffin" => (wm("Muffin"), None),
        "labwc" => (wm("labwc"), None),
        "river" => (wm("river"), None),
        "wayfire" => (wm("Wayfire"), None),
        "niri" => (wm("niri"), None),
        "cosmic-comp" => (wm("cosmic-comp"), None),
        "gala" => (dual("Gala"), None),
        "budgie-wm" => (dual("Budgie"), None),
        "enlightenment" => (dual("Enlightenment"), None),
        "herbstluftwm" => (wm("herbstluftwm"), None),
        "xmonad" => (wm("xmonad"), None),
        "spectrwm" => (wm("spectrwm"), None),
        "fluxbox" => (wm("Fluxbox"), None),
        "icewm" => (wm("IceWM"), None),
        "jwm" => (wm("JWM"), None),
        "metacity" => (wm("Metacity"), None),
        "compiz" => (wm("Compiz"), None),
        "weston" => (wm("Weston"), None),
        "cage" => (wm("cage"), None),
        "dwl" => (wm("dwl"), None),
        "hikari" => (wm("hikari"), None),
        "miracle-wm" => (wm("miracle-wm"), None),
        "treeland" => (wm("Treeland"), None),
        "twin" => (wm("Twin"), None),
        "wmaker" => (wm("Window Maker"), None),
        "sawfish" => (wm("Sawfish"), None),
        _ => return None,
    })
}

/// Shell processes that imply a WM when no WM process itself is
/// visible (e.g. /proc of another mount namespace shows the shell
/// but not the compositor). Only used after a full scan finds no
/// direct WM, so it never pre-empts the real thing.
fn wm_from_shell_comm(comm: &str) -> Option<Wm> {
    match comm {
        "plasmashell" => Some(dual("KWin")),
        // Cinnamon's shell hosts Muffin in-process.
        "cinnamon" => Some(wm("Muffin")),
        _ => None,
    }
}

/// Scan /proc for a known WM process owned by this user. First
/// direct match wins (lowest pid first in practice, so the session
/// WM beats a nested compositor started later); another user's WM
/// on a multi-seat box does not count.
fn scan_proc(session: Option<Session>) -> Option<String> {
    let uid = unsafe { libc::getuid() };
    let mut found: Option<String> = None;
    let mut shell_fallback: Option<Wm> = None;
    crate::utils::scan_dir_while(c"/proc", |name, dirfd| {
        if name.is_empty() || !name.iter().all(u8::is_ascii_digit) {
            return true;
        }
        let mut buf = [0u8; 64];
        let Some(len) = crate::utils::read_line_at(dirfd, name, b"/comm", &mut buf) else {
            return true;
        };
        let Ok(comm) = std::str::from_utf8(&buf[..len]) else {
            return true;
        };
        let direct = wm_from_comm(comm);
        if direct.is_none() && shell_fallback.is_none() {
            if let Some(shell) = wm_from_shell_comm(comm)
                && owned_by(dirfd, name, uid)
            {
                shell_fallback = Some(shell);
            }
            return true;
        }
        let Some((found_wm, forced)) = direct else {
            return true;
        };
        if !owned_by(dirfd, name, uid) {
            return true;
        }
        found = Some(format_wm(found_wm, forced.or(session)));
        false // early exit
    });
    found.or_else(|| shell_fallback.map(|shell| format_wm(shell, session)))
}

fn owned_by(dirfd: i32, name: &[u8], uid: libc::uid_t) -> bool {
    let mut path = [0u8; 32];
    if name.len() >= path.len() {
        return false;
    }
    path[..name.len()].copy_from_slice(name);
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::fstatat(dirfd, path.as_ptr() as *const libc::c_char, &mut st, 0) };
    rc == 0 && st.st_uid == uid
}

/// Env first; `scan` runs only when the environment cannot answer.
fn detect(env: &EnvHints, scan: impl FnOnce(Option<Session>) -> Option<String>) -> Option<String> {
    let session = env.session();
    if let Some(found) = wm_from_env(env) {
        return Some(format_wm(found, session));
    }
    scan(session)
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let env = EnvHints {
        current_desktop: crate::utils::env_trimmed_str(c"XDG_CURRENT_DESKTOP"),
        session_desktop: crate::utils::env_trimmed_str(c"XDG_SESSION_DESKTOP"),
        desktop_session: crate::utils::env_trimmed_str(c"DESKTOP_SESSION"),
        session_type: crate::utils::env_trimmed_str(c"XDG_SESSION_TYPE"),
        wayland_display: crate::utils::env_bytes(c"WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()),
        display: crate::utils::env_bytes(c"DISPLAY").is_some_and(|v| !v.is_empty()),
        hyprland: crate::utils::env_present(c"HYPRLAND_INSTANCE_SIGNATURE"),
        sway: crate::utils::env_present(c"SWAYSOCK"),
        niri: crate::utils::env_present(c"NIRI_SOCKET"),
    };
    let session = env.session();
    let name = detect(&env, scan_proc)?;
    let mut vars = HashMap::with_capacity(3);
    vars.insert("name".into(), name.clone());
    vars.insert("n".into(), name.clone());
    if let Some(session) = session {
        vars.insert("session".into(), session.label().to_string());
    }
    Some((name, vars))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_scan(_: Option<Session>) -> Option<String> {
        panic!("env-known WM must not scan /proc")
    }

    fn procs<'a>(names: &'a [&'a str]) -> impl FnOnce(Option<Session>) -> Option<String> + 'a {
        move |session| {
            let mut shell = None;
            for comm in names {
                if let Some((found, forced)) = wm_from_comm(comm) {
                    return Some(format_wm(found, forced.or(session)));
                }
                if shell.is_none() {
                    shell = wm_from_shell_comm(comm);
                }
            }
            shell.map(|shell| format_wm(shell, session))
        }
    }

    #[test]
    fn kde_wayland_is_kwin_wayland_without_scan() {
        // The target machine: KDE Plasma Wayland.
        let env = EnvHints {
            current_desktop: Some("KDE"),
            desktop_session: Some("plasma"),
            session_type: Some("wayland"),
            wayland_display: true,
            ..Default::default()
        };
        assert_eq!(detect(&env, no_scan).as_deref(), Some("KWin (Wayland)"));
    }

    #[test]
    fn known_desktops_map_to_their_wm() {
        let cases = [
            ("KDE", "x11", "KWin (X11)"),
            ("GNOME", "wayland", "Mutter (Wayland)"),
            ("ubuntu:GNOME", "x11", "Mutter (X11)"),
            ("X-Cinnamon", "x11", "Muffin"),
            ("XFCE", "x11", "Xfwm4"),
            ("MATE", "x11", "Marco"),
            ("COSMIC", "wayland", "cosmic-comp"),
            ("Hyprland", "wayland", "Hyprland"),
            ("i3", "x11", "i3"),
        ];
        for (desktop, kind, expected) in cases {
            let env = EnvHints {
                current_desktop: Some(desktop),
                session_type: Some(kind),
                ..Default::default()
            };
            assert_eq!(
                detect(&env, no_scan).as_deref(),
                Some(expected),
                "{desktop}"
            );
        }
        // DESKTOP_SESSION as a path, flavour suffix stripped.
        let env = EnvHints {
            desktop_session: Some("/usr/share/xsessions/gnome-xorg"),
            display: true,
            ..Default::default()
        };
        assert_eq!(detect(&env, no_scan).as_deref(), Some("Mutter (X11)"));
    }

    #[test]
    fn socket_env_beats_generic_desktop() {
        let env = EnvHints {
            current_desktop: Some("Hyprland"),
            sway: true,
            wayland_display: true,
            ..Default::default()
        };
        // SWAYSOCK is proof of Sway even if the desktop name lies.
        assert_eq!(detect(&env, no_scan).as_deref(), Some("Sway"));
    }

    #[test]
    fn ambiguous_or_missing_env_scans_proc() {
        // LXQt: Openbox or KWin — the process decides.
        let env = EnvHints {
            current_desktop: Some("LXQt"),
            session_type: Some("x11"),
            ..Default::default()
        };
        assert_eq!(
            detect(&env, procs(&["systemd", "lxqt-session", "openbox"])).as_deref(),
            Some("Openbox")
        );
        assert_eq!(
            detect(&env, procs(&["kwin_x11", "lxqt-session"])).as_deref(),
            Some("KWin (X11)")
        );
        // No env at all (ssh into a graphical session, bare tty with
        // a compositor running): comm name proves the session too.
        let env = EnvHints::default();
        assert_eq!(
            detect(&env, procs(&["kwin_wayland", "plasmashell"])).as_deref(),
            Some("KWin (Wayland)")
        );
        assert_eq!(
            detect(&env, procs(&["gnome-shell"])).as_deref(),
            Some("Mutter")
        );
        // Shell-only visibility still implies the WM.
        assert_eq!(
            detect(&env, procs(&["plasmashell"])).as_deref(),
            Some("KWin")
        );
    }

    #[test]
    fn unknown_everywhere_is_none_not_session_name() {
        let env = EnvHints {
            current_desktop: Some("CustomDE"),
            desktop_session: Some("custom-session"),
            session_type: Some("tty"),
            ..Default::default()
        };
        assert_eq!(detect(&env, procs(&["systemd", "sshd", "bash"])), None);
        assert_eq!(detect(&EnvHints::default(), procs(&[])), None);
    }
}
