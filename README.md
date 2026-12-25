# omnifetch

![omnifetch](docs/images/banner-table.svg)

[Русский](README.ru.md)

omnifetch is a Linux system information fetcher written in Rust. It reads system data, prints a compact terminal table, and can emit JSON, SVG, or HTML. The module registry has 86 entries covering the OS and boot setup, desktop and terminal details, hardware, peripherals, network, storage, and custom content. The build has one crate dependency, `libc`.

## Features

![omnifetch features](docs/images/banner-feature-grid.svg)

- Terminal table with themes, gradients, borders, optional Nerd Font icons, and Russian or English row labels.
- JSON output for scripts and SVG or HTML export for sharing.
- ASCII distro logos, image logos in terminals that support Kitty graphics or iTerm2 images, and a plain fallback.
- Built-in presets such as `minimal`, `hardware`, `detailed`, and `fastfetch`, plus user presets in the config directory.
- A TOML-subset config with format templates, progress bars, conditional blocks, and unit settings.
- A `/dev/shm` session cache, network modules gated behind `--network`, and `--privacy` masking for screenshots.

The modules read local kernel interfaces and other system files. Modules that need the network are `publicip` and `weather`; they don't send requests without `--network`, though a fresh cached value can still be printed. See [Configuration](docs/en/configuration.md) for the cache and privacy limits.

## Build and run

```sh
cargo build --release
./target/release/omnifetch
```

The static musl build and the host-specific flags are described in [Building](docs/en/building.md). Full-process timings use the C harness in [Benchmarking](docs/en/benchmarking.md).

## Usage examples

```sh
omnifetch
omnifetch --preset minimal
omnifetch --json
omnifetch -m os,memory,disk
omnifetch --theme nord --logo mini
omnifetch --network -m localip,publicip,weather
omnifetch --privacy
omnifetch --config ~/.config/omnifetch/config.toml --check-config
```

Run `omnifetch --help` for every flag. `omnifetch --list-modules`, `--list-presets`, and `--list-themes` print the available IDs, presets, and palettes.

## Configuration

The optional config file is `~/.config/omnifetch/config.toml` (or a path chosen through `$OMNIFETCH_CONFIG`, `$XDG_CONFIG_HOME`, or `--config`). A minimal example:

```toml
modules = [title, separator, os, kernel, memory, disk, colors]

[style]
theme = nord

[format]
memory = "{used} / {total} {bar} {pct}%"
```

Invalid values produce a warning and fall back to defaults. Use `--check-config` to validate a file, and `--gen-config -` to print the example template.

## Documentation

| Document | Contents |
| --- | --- |
| [Configuration](docs/en/configuration.md) | File discovery, syntax, settings, network, units, cache, and privacy |
| [Templates](docs/en/templates.md) | Expressions, filters, bars, conditionals, arithmetic, and validation |
| [Presets](docs/en/presets.md) | Built-in presets, user preset files, selection order, and merging |
| [Building](docs/en/building.md) | Release, static musl, checks, and benchmark commands |
| [Benchmarking](docs/en/benchmarking.md) | C spawn harness, stdout checks, and `--timing` |

The Russian documentation is in [docs/ru/](docs/ru/configuration.md).
