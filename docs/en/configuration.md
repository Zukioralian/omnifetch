# Configuration

[Русский](../ru/configuration.md) | [README](../../README.md)

omnifetch reads an optional configuration file in a small TOML subset. The file can select modules, a theme, a logo, row labels, format templates, network settings, and display options. Command-line flags override settings from the file. See [Presets](presets.md) for preset loading and [Templates](templates.md) for `[format]` syntax.

## File discovery

`-c` / `--config PATH` names a file directly. Without it, omnifetch checks these locations in order and uses the first file that exists:

1. `$OMNIFETCH_CONFIG`
2. `$XDG_CONFIG_HOME/omnifetch/config.toml`
3. `$HOME/.config/omnifetch/config.toml`

Missing candidates are skipped. An explicit `--config` path that can't be read stops the run with status 2. A discovered file that exists but can't be read produces a warning and the built-in defaults at runtime. When no file is found, built-in defaults apply.

The recommended location is `~/.config/omnifetch/config.toml`.

## Syntax

The parser understands a subset of TOML:

- `key = value` assignments and `[section]` headers. Supported sections are `bar`, `border`, `style`, `keys`, `format`, `values`, `network`, and `units`.
- Comments start with `#` outside quoted strings and run to the end of the line.
- Bare values need no quotes. Double-quoted strings support `\"`, `\\`, `\n`, `\t`, and `\r` escapes. Single-quoted strings are literal.
- Booleans are the unquoted words `true` and `false`. Integers are unquoted decimal numbers.
- Lists such as `modules = [title, os, memory]` use commas and can span several lines. Bare and quoted module IDs are accepted.
- Module IDs are case-insensitive and stored in lowercase. Unknown module IDs are errors.
- Unknown sections or setting names inside a section are errors. Nested tables and inline tables aren't supported.

An unquoted top-level `theme` selects a built-in theme. A quoted top-level `theme = "Adwaita Dark"` is treated as a `[values]` override for the `theme` module, matching older configs; write the palette under `[style]` as `theme = nord` instead.

`--check-config` parses the file without collecting data. Errors go to stderr and exit with status 1. Warnings, such as unused layout templates or unknown template variables, also go to stderr but keep status 0. A normal run reports invalid values as a warning, uses the default for each invalid setting, and continues.

```sh
omnifetch --config ~/.config/omnifetch/config.toml --check-config
```

## Example

```toml
logo = auto
color = true
cache = true
modules = [
    title, separator, os, host, kernel, uptime,
    memory, disk, colors
]

[bar]
width = 16
fill = "█"
empty = "░"

[style]
theme = nord
bold_key = true
key_color = "#88c0d0"
title_color = "#81a1c1"

[keys]
memory = "RAM"
disk = "Storage"

[format]
memory = "{used} / {total} {bar} {pct}%"
disk = "{mount} {used} / {total} ({pct}%)"

[network]
timeout_ms = 2000
foreground_timeout_ms = 200

[units]
binary_prefix = iec
space_before_unit = true
```

## Top-level settings

| Setting | Default | Meaning |
| --- | --- | --- |
| `logo` | `auto` | `auto`, `none`, `mini`, `top`, or a distro ID. `top` places the logo above the table. |
| `fast` | `false` | Select the built-in `minimal` module set when no higher-priority selection applies. |
| `cache` | `true` | Use the module data cache in `/dev/shm/omnifetch`. `false` disables cache reads and writes. |
| `color` | `true` | Emit colors. `--no-color` and a present `NO_COLOR` environment variable also disable them. |
| `preset` | unset | Select a built-in or user preset. See [Presets](presets.md). |
| `description` | unset | Description shown for a user preset by `--list-presets`. Ignored in the main config. |
| `modules` | 14 default modules | Ordered module list selection. |
| `privacy` | `false` | Mask identity data, addresses, serials, and home paths in output. `--privacy` enables it; `--no-privacy` overrides `privacy = true`. |
| `show_errors` | `false` | Explain on stderr why requested modules were empty or skipped. `--show-errors` enables it. |
| `disk_folders` | empty | Absolute mountpoints to consider for the `disk` module, for example `["/", "/home"]`. Trailing slashes are removed and duplicates dropped. |
| `disk_show_removable` | `true` | Include removable filesystems in `disk`. |
| `disk_show_btrfs_subvolumes` | `false` | Include Btrfs subvolumes in `disk`. |
| `gpu_hide_integrated` | `false` | Hide integrated GPUs from the `gpu` module. |
| `gpu_hide_discrete` | `false` | Hide discrete GPUs from the `gpu` module. |
| `title_fqdn` | `false` | Show the fully qualified host name in `title` instead of the short name. |
| `logo_padding_left` | `0` | Spaces before the ASCII logo, from 0 to 64. |
| `logo_padding_right` | `3` | Gap between a side logo and the text column, from 0 to 64. |
| `logo_padding_top` | `0` | Blank lines above the logo, from 0 to 64. |
| `logo_padding_bottom` | unset | Blank lines below the logo, from 0 to 64. The unset default keeps one blank line below a top logo and none beside the table. |
| `image` | unset | Path to a logo image. Kitty accepts PNG only; iTerm2 accepts PNG, JPEG, or GIF. An empty value means no image. |
| `image_cols` | unset | Image width in terminal cells, from 1 to 200. |
| `image_rows` | unset | Image height in terminal cells, from 1 to 100. |
| `image_protocol` | `auto` | `auto`, `kitty`, `iterm2`, or `none`. Sixel isn't supported. |
| `border` | `false` | Boolean alias for `[border] enabled`. |
| `theme` | unset | Unquoted built-in palette name, equivalent to `[style] theme`. |

The default `modules` list is `title, separator, os, host, kernel, uptime, packages, shell, terminal, cpu, gpu, memory, disk, colors`.

A logo image is shown only in a color terminal table. Piped output, JSON, exports, `logo = none`, and `--no-color` don't emit image escape sequences. A terminal without the selected protocol falls back to the ASCII logo, as does a file format that the selected protocol doesn't accept. `--image` overrides the configured path; `--image-cols`, `--image-rows`, and `--image-protocol` override the matching settings. An image is suppressed by a border unless it has the `top` layout.

## `[bar]`

| Setting | Default | Meaning |
| --- | --- | --- |
| `width` | `16` | Bar width in cells. The template renderer caps a drawn bar at 4096 cells. |
| `fill` | `"■"` | String repeated for the filled part. |
| `empty` | `" "` | String repeated for the empty part. |
| `yellow_at` | `60` | Percentage threshold for yellow `bar_color` output. |
| `red_at` | `85` | Percentage threshold for red `bar_color` output. |
| `mono` | `false` | Draw `bar_color` without ANSI colors. |

`yellow_at` must be less than `red_at`, and both must be integers from 0 to 100. `bar_color` is green below `yellow_at`, yellow from `yellow_at` through `red_at`, and red above `red_at`.

## `[border]`

| Setting | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Wrap the table in a Unicode border. |
| `title_align` | `left` | Title alignment: `left`, `center`, or `right`. |

`--border` enables the border regardless of this setting. `--border-title` overrides the alignment.

## `[style]`

| Setting | Default | Meaning |
| --- | --- | --- |
| `theme` | unset | Built-in palette: `catppuccin`, `tokyo-night`, `nord`, `gruvbox`, `dracula`, or `rose-pine`. Case-insensitive. |
| `separator` | `": "` | Text between a row label and its value, up to 32 characters. An empty string is accepted. |
| `key_width` | `0` | Pad row labels to this visible width, from 0 to 64. `0` disables padding. |
| `key_padding_left` | `0` | Spaces before each row label, from 0 to 64. |
| `separator_color` | unset | Color for the separator. |
| `key_color` | unset | Color for row labels. |
| `title_color` | unset | Color for the `title` row. |
| `title_user_color` | unset | Color for the user part of `title`. |
| `title_at_color` | unset | Color for the `@` in `title`. |
| `title_host_color` | unset | Color for the host part of `title`. |
| `bold_key` | `true` | Render row labels in bold. |
| `key_language` | `en` | Default row label language: `en`, `ru`, or `auto`. `auto` selects Russian when the first nonempty of `LC_ALL`, `LC_MESSAGES`, and `LANG` is a `ru` locale. |
| `disable_linewrap` | `false` | On a terminal, clip long lines at the right edge instead of letting them wrap. No effect in pipes, JSON, or exports. |

A color is `#RRGGBB` or one of `black`, `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`, `white`, `gray`, `grey`, and `bright_red`, `bright_green`, `bright_yellow`, `bright_blue`, `bright_magenta`, `bright_cyan`, `bright_white`. Names are case-insensitive. Invalid colors are config errors.

Unset colors come from the selected theme. `title_user_color`, `title_at_color`, and `title_host_color` override `title_color` for their part of the title, and `title_color` overrides the theme. `--theme` overrides the configured theme. Row labels set in `[keys]` override generated labels. `--key-language` overrides `key_language`, and `--nerd` or `--nerd-only` changes generated labels. JSON output isn't translated by `key_language`.

## `[keys]`, `[values]`, and `[format]`

These sections map module IDs to strings. IDs are case-insensitive. They are validated at load time and by `--check-config`.

`[keys]` sets a custom row label:

```toml
[keys]
memory = "RAM"
disk = "Storage"
```

`[values]` replaces a module's collected value with a literal string. The replacement is passed to `[format]` templates as `{val}` and `{value}`. Layout modules and `title` ignore `[values]`; `--check-config` warns about ineffective entries. Literal values are user-authored text, so `--privacy` doesn't mask them. A cached collected value can shadow a `[values]` entry until the cache expires or is cleared; `--no-cache` avoids that.

`[format]` sets a template for a module's displayed value:

```toml
[format]
memory = "{used} / {total} {bar} {pct}%"
```

`separator`, `break`, and `colors` ignore format templates. If a module's format is missing, its collected display value is printed unchanged. The template language, filters, conditionals, and arithmetic are covered in [Templates](templates.md).

`[format] custom` is rendered as a template with no module variables, so it can use built-in functions such as `env()` and `date()`. `[format] command` is different: its value is passed to `/bin/sh -c` as a shell command, and its standard output with trailing whitespace removed becomes the row value. It isn't rendered as a template and doesn't expand `{...}` itself. The command runs with the user's permissions and can read or modify anything the user can. Only use a configuration file whose `[format] command` value is trusted. `--check-config` doesn't execute it.

## `[network]`

| Setting | Default | Meaning |
| --- | --- | --- |
| `weather_ip` | `"5.9.243.187"` | Address used for the weather request. |
| `weather_host` | `"wttr.in"` | Host name used for the weather request. |
| `weather_location` | `""` | Location passed to wttr.in. Empty lets wttr.in locate by the request's source IP. |
| `weather_format` | `"1"` | wttr.in `format` value. It is percent-encoded by the weather collector. |
| `weather_unit` | `metric` | `metric` or `imperial`. `imperial` adds `&u` to the wttr.in request. |
| `publicip_host` | `"myip.opendns.com"` | Primary public IP lookup host. |
| `publicip_fallback` | `"icanhazip.com"` | Fallback public IP lookup host. |
| `timeout_ms` | `1500` | Long network deadline in milliseconds, from 10 to 10000. Used for background refreshes and explicit `--network --no-cache`. |
| `foreground_timeout_ms` | `150` | Short foreground deadline in milliseconds, from 10 to 10000, for a cold network module without a cached value. |

The `publicip` and `weather` modules don't generate network traffic without `--network`. A fresh cached value can still be printed without the flag. With `--network`, a cached value is shown right away and stale values refresh in the background; only `--network --no-cache` waits for the long deadline. With `cache = false` or a cold failed lookup, the short foreground deadline bounds the wait. Network requests still go to the configured hosts when enabled; `--privacy` masks the displayed result, not the request.

## `[units]`

| Setting | Default | Meaning |
| --- | --- | --- |
| `binary_prefix` | `iec` | `iec` uses 1024-based units and labels such as `KiB` and `GiB`. `si` uses 1000-based units and labels such as `KB` and `GB`. |
| `ndigits` | unset | Number of fractional digits for size filters and fixed-unit output, from 0 to 6. Unset keeps each place's built-in precision. |
| `space_before_unit` | `true` | Put a space between a number and its unit. |

These settings affect formatted sizes from modules and from template size filters. `gib`, `mib`, and `kib` are always binary. `gb`, `mb`, and `kb` follow `binary_prefix`. See [Templates](templates.md) for the filter table.

## Cache and privacy

Module data is cached in `/dev/shm/omnifetch`, a tmpfs path that doesn't survive a reboot. Some live modules are always collected fresh. `cache = false` or `--no-cache` disables cache reads and writes; `--no-cache` also skips freshness checks and lets `--network --no-cache` wait for the long network deadline. The cache is tied to the config file and package database state, so editing the config or installing packages invalidates affected records. Cache writes happen before output masking, so a privacy run doesn't store masked values in the cache.

`--privacy` masks the user and host name in `title`, the `users` module, IPv4, IPv6 and MAC addresses, serial numbers and other secret fields such as SSIDs and UUIDs, and home path segments in collected output and template variables. `$HOME` becomes `~`, other `/home/<name>`, `/media/<name>`, and `/run/media/<name>` segments become `***`, `env(USER)`, `env(LOGNAME)`, and `env(HOSTNAME)` become `***`, and `env(HOME)` becomes `~`. Values set directly in `[values]` and arbitrary text in the config aren't masked; `[format] command` output isn't masked either. In a `custom` template, only helper results such as `env()` pass through scrubbing, while literal template text stays as written. Masking applies to table, JSON, and export output. It doesn't hide network requests from the configured endpoints.

## CLI override order

CLI flags are applied after the config file and any selected user preset. Module selection has its own priority: `-m` / `--modules`, then CLI preset resolution (`-p`, `--all`, `--fast`), then config `preset`, config `fast`, and finally config `modules`. See [Presets](presets.md) for the exact order and merging rules.

`--theme`, `--logo`, `--logo-mini`, `--logo-top`, `--border`, `--border-title`, `--no-color`, `--privacy`, `--no-privacy`, `--show-errors`, `--key-language`, image flags, `--network`, `--exclude`, and `--no-cache` control the corresponding behavior for one run.
