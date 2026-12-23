//! Built-in color palettes, Truecolor gradients and ASCII distro logos.

pub struct Theme {
    pub name: &'static str,
    pub key_color: &'static str,
    pub title_color: &'static str,
    pub accent_color: &'static str,
    pub border_color: &'static str,
}

pub const THEMES: &[Theme] = &[
    Theme {
        name: "catppuccin",
        key_color: "\x1b[38;2;137;180;250m",
        title_color: "\x1b[38;2;203;166;247m",
        accent_color: "\x1b[38;2;245;194;231m",
        border_color: "\x1b[38;2;147;153;178m",
    },
    Theme {
        name: "tokyo-night",
        key_color: "\x1b[38;2;122;162;247m",
        title_color: "\x1b[38;2;187;154;247m",
        accent_color: "\x1b[38;2;224;175;104m",
        border_color: "\x1b[38;2;86;95;137m",
    },
    Theme {
        name: "nord",
        key_color: "\x1b[38;2;136;192;208m",
        title_color: "\x1b[38;2;129;161;193m",
        accent_color: "\x1b[38;2;235;203;139m",
        border_color: "\x1b[38;2;76;86;106m",
    },
    Theme {
        name: "gruvbox",
        key_color: "\x1b[38;2;250;189;47m",
        title_color: "\x1b[38;2;254;128;25m",
        accent_color: "\x1b[38;2;184;187;38m",
        border_color: "\x1b[38;2;146;131;116m",
    },
    Theme {
        name: "dracula",
        key_color: "\x1b[38;2;189;147;249m",
        title_color: "\x1b[38;2;255;121;198m",
        accent_color: "\x1b[38;2;80;250;123m",
        border_color: "\x1b[38;2;98;114;164m",
    },
    Theme {
        name: "rose-pine",
        key_color: "\x1b[38;2;235;188;186m",
        title_color: "\x1b[38;2;196;167;231m",
        accent_color: "\x1b[38;2;246;193;119m",
        border_color: "\x1b[38;2;110;106;134m",
    },
];

pub fn find_theme(name: &str) -> Option<&'static Theme> {
    THEMES.iter().find(|t| t.name.eq_ignore_ascii_case(name))
}

pub struct Gradient {
    pub name: &'static str,
    pub colors: &'static [(u8, u8, u8)],
}

pub const GRADIENTS: &[Gradient] = &[
    Gradient {
        name: "rainbow",
        colors: &[
            (255, 0, 0),
            (255, 127, 0),
            (255, 255, 0),
            (0, 255, 0),
            (0, 0, 255),
            (75, 0, 130),
            (148, 0, 211),
        ],
    },
    Gradient {
        name: "sunset",
        colors: &[
            (255, 94, 77),
            (255, 159, 67),
            (254, 202, 87),
            (255, 107, 107),
        ],
    },
    Gradient {
        name: "cyberpunk",
        colors: &[(255, 0, 128), (0, 255, 255), (255, 255, 0)],
    },
    Gradient {
        name: "synthwave",
        colors: &[
            (255, 113, 206),
            (1, 205, 254),
            (5, 255, 161),
            (185, 103, 255),
        ],
    },
    Gradient {
        name: "fire",
        colors: &[(255, 69, 0), (255, 140, 0), (255, 215, 0)],
    },
    Gradient {
        name: "ice",
        colors: &[(0, 191, 255), (135, 206, 250), (224, 255, 255)],
    },
    Gradient {
        name: "matrix",
        colors: &[(0, 255, 70), (0, 180, 50), (0, 100, 30)],
    },
    Gradient {
        name: "dracula",
        colors: &[(189, 147, 249), (255, 121, 198), (139, 233, 253)],
    },
];

pub fn find_gradient(name: &str) -> Option<&'static Gradient> {
    GRADIENTS.iter().find(|g| g.name.eq_ignore_ascii_case(name))
}

/// Parse a `[style]` color value into an ANSI SGR sequence. Accepts
/// `#RRGGBB` truecolor and the same color names the template engine
/// understands (`red`, `bright_cyan`, `gray`/`grey`, ...). Returns `None`
/// for anything else so `--check-config` can reject it.
pub fn parse_color_spec(spec: &str) -> Option<String> {
    let spec = spec.trim();
    if let Some(hex) = spec.strip_prefix('#') {
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        return Some(format!(
            "\x1b[38;2;{};{};{}m",
            channel(0)?,
            channel(2)?,
            channel(4)?
        ));
    }
    // Case-insensitive name match without allocating a lowercased copy.
    let code = [
        ("black", 30),
        ("red", 31),
        ("green", 32),
        ("yellow", 33),
        ("blue", 34),
        ("magenta", 35),
        ("cyan", 36),
        ("white", 37),
        ("gray", 90),
        ("grey", 90),
        ("bright_red", 91),
        ("bright_green", 92),
        ("bright_yellow", 93),
        ("bright_blue", 94),
        ("bright_magenta", 95),
        ("bright_cyan", 96),
        ("bright_white", 97),
    ]
    .into_iter()
    .find_map(|(name, code)| spec.eq_ignore_ascii_case(name).then_some(code))?;
    Some(format!("\x1b[{code}m"))
}

pub fn valid_color_spec(spec: &str) -> bool {
    parse_color_spec(spec).is_some()
}

pub struct DistroLogo {
    pub id: &'static str,
    pub full: &'static [&'static str],
    pub mini: &'static [&'static str],
    pub default_color: &'static str,
}

pub const LOGOS: &[DistroLogo] = &[
    DistroLogo {
        id: "void",
        full: &[
            "       _______      ",
            "      /     _ \\     ",
            "     /    /   \\\\    ",
            "    /    /  |  \\\\   ",
            "   /    /  /    \\\\  ",
            "  /    /__/      \\\\ ",
            " /_________________\\",
        ],
        mini: &[" __ ", "(_/\\", "    "],
        default_color: "\x1b[32m",
    },
    DistroLogo {
        id: "arch",
        full: &[
            "      /\\      ",
            "     /  \\     ",
            "    /\\   \\    ",
            "   /      \\   ",
            "  /   ,,   \\  ",
            " /   |  |  -\\ ",
            "/_-''    ''-_\\",
        ],
        mini: &["  /\\  ", " /  \\ ", "/_''\\"],
        default_color: "\x1b[36m",
    },
    DistroLogo {
        id: "ubuntu",
        full: &[
            "         _      ",
            "     ---(_)     ",
            " _/  ---  \\     ",
            "(_) |   |       ",
            "  \\  --- _/     ",
            "     ---(_)     ",
        ],
        mini: &[" _ ", "(_)", "   "],
        default_color: "\x1b[38;2;233;84;32m",
    },
    DistroLogo {
        id: "debian",
        full: &[
            "  _____  ",
            " / ____| ",
            "| |  __  ",
            "| | |_ | ",
            "| |__| | ",
            " \\_____| ",
        ],
        mini: &[" ___ ", "| . \\", "|___/"],
        default_color: "\x1b[31m",
    },
    DistroLogo {
        id: "fedora",
        full: &[
            "      _____   ",
            "     /   __)\\ ",
            "     |  /  \\ \\",
            "  ___|  |__/ /",
            " / (_|  ____/ ",
            "| /  | |      ",
            "\\ \\__/ |      ",
            " \\____/       ",
        ],
        mini: &[" ___ ", "/ __)", "\\__/"],
        default_color: "\x1b[34m",
    },
    DistroLogo {
        id: "nixos",
        full: &[
            "  \\\\  \\\\ //  ",
            " ==\\\\__\\\\/   ",
            "   //   \\\\== ",
            "  // //  \\\\  ",
        ],
        mini: &["\\\\ //", " //\\\\"],
        default_color: "\x1b[34m",
    },
    DistroLogo {
        id: "gentoo",
        full: &[
            " _-----_  ",
            "(       \\ ",
            "\\    0   \\",
            " \\        )",
            " /      _/ ",
            "(     _-   ",
            " ====      ",
        ],
        mini: &[" _- ", "(_  ", " =  "],
        default_color: "\x1b[35m",
    },
    DistroLogo {
        id: "linux",
        full: &[
            "    .--.    ",
            "   |o_o |   ",
            "   |:_/ |   ",
            "  //   \\ \\  ",
            " (|     | ) ",
            "/'\\_   _/`\\ ",
            "\\___)=(___/ ",
        ],
        mini: &[" .--. ", "|o_o |", "|:_/ |"],
        default_color: "\x1b[33m",
    },
];

pub fn get_logo(id: &str) -> &'static DistroLogo {
    // ASCII case-insensitive substring search, no lowercased copy of `id`.
    let haystack = id.as_bytes();
    for logo in LOGOS {
        let needle = logo.id.as_bytes();
        if haystack.len() >= needle.len()
            && haystack
                .windows(needle.len())
                .any(|w| w.eq_ignore_ascii_case(needle))
        {
            return logo;
        }
    }
    // Default fallback to linux
    &LOGOS[LOGOS.len() - 1]
}
