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
- `force-unwind-tables=no` and `--no-eh-frame-hdr` drop unwind metadata from the musl release image. Host `cargo test` stays on the GNU target and keeps the default tables.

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

Full-process timings, stdout comparison, and the limits of `--timing` are in [Benchmarking](benchmarking.md). Build the C harness and measure the musl binary:

```sh
clang -O2 -Wall -Wextra -o bench/harness bench/harness.c
bench/harness --warmup 50 --runs 200 -- \
    ./target/x86_64-unknown-linux-musl/release/omnifetch --logo none
```
