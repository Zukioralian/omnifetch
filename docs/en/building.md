# Building

[Русский](../ru/building.md) | [README](../../README.md)

omnifetch builds with Cargo. It targets Linux and depends on the `libc` crate plus the Rust standard library.

## Prerequisites

A Rust toolchain with Rust 2024 edition support is required. The checks for version 0.1.0 used `rustc 1.100.1` and `cargo 1.100.1`. Cargo and rustup must be on `PATH`. Building the static musl artifact also needs the musl target installed for the toolchain used in the command.

## Local release build

From the repository root:

```sh
cargo build --release
./target/release/omnifetch
```

The binary is `target/release/omnifetch`.

The repository's `.cargo/config.toml` sets `-C target-cpu=native` for the default target on this host. The resulting binary may use instructions available on the build CPU and can fail on older CPUs. Build on a machine with a compatible CPU baseline, or use the musl target configuration described below when the binary has to run on other x86-64 machines.

The release profile in `Cargo.toml` uses `opt-level = "s"`, fat link-time optimization, one codegen unit, `panic = "abort"`, and symbol stripping. `build.rs` embeds logo art from `assets/` into generated tables at compile time. Changing files under `assets/` or changing `build.rs` triggers a rebuild of the generated logo data.

## Static musl build

Install the musl target and build:

```sh
rustup +nightly target add x86_64-unknown-linux-musl
cargo +nightly build --release --target x86_64-unknown-linux-musl
```

The artifact is `target/x86_64-unknown-linux-musl/release/omnifetch`. This command was used for the 0.1.0 checks and passed.

For the musl target, `.cargo/config.toml` sets different flags from the default build:

- `target-cpu=x86-64-v2` keeps instruction selection above the generic x86-64 baseline without using the build host's full CPU features. The artifact requires an x86-64-v2 CPU.
- `relocation-model=static` links an `ET_EXEC` image without dynamic relocations. The main executable loses ASLR; stack and mmap ASLR remain. Removing this flag restores a static PIE layout.
- `--gc-sections`, `-z noseparate-code`, and `--build-id=none` reduce unused sections and image overhead.

The musl artifact is statically linked and doesn't need a dynamic loader or system libc. It still reads local procfs, sysfs, and other system files at runtime.

## Checks

The following commands pass on the current tree:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The test suite covers library and binary targets. Formatting and lint checks don't replace runtime verification of output, configuration diagnostics, JSON validity, privacy masking, and cache behavior.

A quick local smoke test:

```sh
cargo run --release -- --list-modules
cargo run --release -- --help
cargo run --release -- --gen-config - > /tmp/omnifetch-example.toml
cargo run --release -- --config /tmp/omnifetch-example.toml --check-config
cargo run --release -- --json
```

`--gen-config -` writes the example template to standard output. The generated config should pass `--check-config`.

## Benchmarking

The warmed-cache path is short enough that process startup dominates, so use a benchmark tool that skips shell startup:

```sh
hyperfine -N --warmup 10 --runs 100 \
    ./target/x86_64-unknown-linux-musl/release/omnifetch
hyperfine -N --warmup 10 --runs 100 \
    ./target/x86_64-unknown-linux-musl/release/omnifetch --no-cache
```

On the development machine used for the 0.1.0 checks, 100 runs after 10 warmups gave these medians:

| Command | Median |
| --- | ---: |
| `omnifetch` with a warmed cache | 0.825 ms |
| `omnifetch --no-cache` | 2.498 ms |

Times depend on the CPU, storage, loaded modules, and cache state. Those numbers are a local measurement, not a guarantee for other systems. Use `--all` and `--no-cache` to measure the broad cold path, or select specific modules with `-m` to compare changes in one collector.
