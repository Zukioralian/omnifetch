# Presets

[Русский](../ru/presets.md) | [README](../../README.md)

Built-in presets select an ordered module list. They don't change the logo, theme, labels, or templates. User preset files can change those settings as well as the module list.

```sh
omnifetch --list-presets
omnifetch --preset minimal
omnifetch -p modern
omnifetch --all
omnifetch --fast
```

Names are case-insensitive. An optional `.toml` or `.TOML` suffix is accepted. `--list-presets` shows descriptions and sources; its module counts exclude `title`, `separator`, and `break`.

## Built-in choices

| Name | Module selection |
| --- | --- |
| `minimal` | `title`, `separator`, `os`, `kernel`, `uptime`, `memory` |
| `pfetch` | `title`, `os`, `host`, `kernel`, `uptime`, `packages`, `memory` |
| `nitch` | The `pfetch` list plus `shell`, before `memory` |
| `paleofetch` | OS, host, kernel, uptime, packages, shell, terminal, CPU, GPU, memory, with title and separator |
| `compact` | A dense list including WM, disk, and colors, without blank-line modules |
| `hardware` | Host, board, BIOS, chassis, CPU/cache/temperature, GPU, memory, physical memory, swap, disks, battery, display |
| `catnap` | System and hardware basics plus terminal, WM, DE, theme, and icons |
| `macchina` | Host-first list including CPU temperature, swap, disk, and battery |
| `sysprint` | System, session, and hardware sections separated by `break` |
| `neofetch` | Neofetch 7.x-style selection, including resolution, WM theme, icons, and colors |
| `modern` | Load, processes, CPU temperature and usage, local IP, and the usual system/hardware modules |
| `fastfetch` | Fastfetch-style selection including display, fonts, cursor, swap, power adapter, and locale |
| `detailed` | Broad system, desktop, hardware, and local-network selection without the monitoring-focused modules |
| `all` | All local module IDs, including layout, detail, custom, and command modules |

These names describe module selections, not compatibility modes or byte-for-byte copies of other tools. A selected module may have nothing to report on the current machine.

`--all` always selects the built-in `all`; `--fast` always selects the built-in `minimal`. Neither resolves user files. `all` doesn't include `publicip` or `weather`. `--network` enables network requests and adds those two modules when the selection doesn't come from `-m`:

```sh
omnifetch --all --network
omnifetch -p modern --network
omnifetch -m os,memory
omnifetch -m os,publicip --network
```

## Selection precedence

Module selection follows this order, regardless of the order of the different flags:

1. CLI `-m` / `--modules`
2. Modules resolved by CLI `-p` / `--preset`
3. CLI `--all`
4. CLI `--fast`
5. Config `preset`
6. Config `fast = true`
7. Config `modules`, or the default list

A settings-only user preset supplies no module list, so the existing config list remains. CLI `-p` still loads and applies its settings alongside `-m`; only its module list loses to `-m`. In contrast, `-m` skips a config-sourced `preset` entirely, including its settings. An explicit `-p` also prevents lower-priority selectors such as `--all` from taking effect, even when that preset only changes settings.

```sh
omnifetch -p modern --fast
omnifetch -p pocket -m os,memory
```

The first command selects `modern`. The second uses `pocket` settings but only the two requested modules; `pocket` must first be installed as described below. `--exclude` removes modules after selection, including modules appended by `--network`.

In the main config, `preset` takes precedence over `modules`:

```toml
preset = modern
```

Inside a user preset file, the rule differs: an explicit `modules` list prevents that file's `preset` base from being resolved.

## Install an example preset

From the repository root, with `omnifetch` on `PATH`:

```sh
preset_dir="${XDG_CONFIG_HOME:-$HOME/.config}/omnifetch/presets"
mkdir -p "$preset_dir"
cp -i examples/presets/pocket.toml "$preset_dir/pocket.toml"
omnifetch -p pocket
```

The repository's [example presets](../../examples/presets/) aren't built-ins and aren't installed automatically:

| File | Settings and selection |
| --- | --- |
| `aurora.toml` | Top logo, border, catppuccin theme, desktop modules, 20-cell memory bar |
| `rice.toml` | Mini logo, tokyo-night theme, terminal/font/editor modules, custom labels and memory format |
| `workstation.toml` | Nord theme, hardware and temperature modules, memory and disk formats |
| `pocket.toml` | Mini logo, rose-pine theme, seven entries including title, shell, WM, and memory |
| `retro.toml` | Gruvbox theme, border, Neofetch-style selection |
| `dev.toml` | Dracula theme, editor, development environments, containers, and memory bar |

## Create a user preset

User files use the same TOML subset as the main config. This command creates `desk.toml`; use another name if that file already exists:

```sh
preset_dir="${XDG_CONFIG_HOME:-$HOME/.config}/omnifetch/presets"
mkdir -p "$preset_dir"
cat > "$preset_dir/desk.toml" <<'EOF'
description = "Desktop with a memory bar"
preset = modern
theme = nord
logo = mini

[keys]
memory = "RAM"

[format]
memory = "{used} / {total} {bar:20} {pct}%"
EOF
omnifetch --config "$preset_dir/desk.toml" --check-config
omnifetch -p desk
```

Resolution searches these directories in order, skipping duplicates:

1. `$XDG_CONFIG_HOME/omnifetch/presets`, when the environment variable is nonempty
2. `$HOME/.config/omnifetch/presets`, when `HOME` is nonempty

Within a directory, an exact `<name>.toml` match is tried first, then case-insensitive stem and extension matches. A user file wins over a built-in of the same name. Names contain only ASCII letters, digits, `-`, `_`, or `.`, can't begin with `.`, and can't contain `..`. Paths such as `-p ./desk.toml` aren't accepted. For a file outside the preset directories, use `--config /path/to/desk.toml` instead, which loads it as the main config.

Only explicitly set scalar settings override the current config. `[keys]`, `[format]`, and `[values]` merge per module; omitted entries remain unchanged. A base preset applies first, followed by the outer file. Rendering overrides such as `--logo`, `--border`, and `--no-color` apply after the preset. See [Templates](templates.md) for format expressions.

A file containing only `theme = nord` keeps the config module list. A file containing `fast = true` and no module list or base-provided selection chooses built-in `minimal`. To select modules directly:

```toml
description = "Small desktop selection"
modules = [title, os, wm, memory]
theme = nord
```

A custom `modern.toml` can contain `preset = modern` to extend the built-in. Files already visited in a base chain are skipped during lookup, so the file doesn't load itself again. Other user bases are allowed; missing bases, unresolved cycles, and chains beyond the nesting limit produce an error. The resolver limits nested base expansion to eight links. Empty files that set nothing are rejected.

## Check failures

An unknown, unreadable, or invalid CLI preset returns status 2. A broken user file doesn't silently fall back to a built-in with the same name. A failed config-sourced preset prints a warning and falls back to the config module list.

```sh
omnifetch --config "$preset_dir/desk.toml" --check-config
omnifetch --list-presets
omnifetch -p desk --show-errors
```

`--check-config` checks the selected config and parses a directly referenced user preset, but it doesn't fully resolve every nested base chain. Loading with `-p` tests runtime resolution. `--list-presets` reports source paths and parse problems; it isn't a complete validation pass. A normal run without a preset request doesn't search user preset directories.
