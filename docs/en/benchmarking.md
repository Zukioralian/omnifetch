# Benchmarking

[Русский](../ru/benchmarking.md) | [README](../../README.md)

The warmed-cache path is short enough that process startup dominates. Measure the full spawn-to-exit time of the binary. `--timing` starts its clock after bring-up and adds `Instant::now()` around every module. `hyperfine` still reports a mean that moves with outliers. The reference tool in this repository is the C harness in `bench/harness.c`.

## Build the harness

A C compiler is enough:

```sh
clang -O2 -Wall -Wextra -o bench/harness bench/harness.c
```

`gcc` works the same way. The compiled `bench/harness` file is local and is not committed.

## Compare stdout

`--check` runs each command once, captures stdout, and fails if the byte streams differ. Use it before timing two builds:

```sh
bench/harness --check -- \
    ./target/x86_64-unknown-linux-musl/release/omnifetch --logo none -- \
    /path/to/other/omnifetch --logo none
```

Separate commands with `--`. The harness does not start a shell.

## Time a binary

```sh
bench/harness --warmup 50 --runs 200 -- \
    ./target/x86_64-unknown-linux-musl/release/omnifetch --logo none
```

Several commands in one invocation:

```sh
bench/harness --warmup 50 --runs 200 -- \
    ./target/x86_64-unknown-linux-musl/release/omnifetch --logo none -- \
    ./target/x86_64-unknown-linux-musl/release/omnifetch --logo none --no-cache
```

Defaults are `--warmup 40`, `--runs 150`, and `--cpu 0`. `--cpu N` pins the harness to that CPU. Pass `--cpu -1` to leave affinity unchanged.

For each command the harness prints:

- **wall**: `CLOCK_MONOTONIC_RAW` from `posix_spawn` to `wait4`
- **cpu**: child user time plus system time from `rusage`

Each line shows min, median, and p90. Prefer the median. The min is the quietest sample; p90 shows how noisy the machine was.

stdout and stderr of the measured binary go to `/dev/null`, so a terminal does not inflate the run.

## What the numbers include

The wall time includes process creation, the dynamic loader when the binary needs one, the collector work, and exit. A static musl `omnifetch` and a 16 KiB static fetcher therefore sit closer to a statically linked empty program than to `/bin/true`, which is a dynamically linked glibc binary.

`--timing` is still useful for seeing which module is expensive inside one process. It is the wrong tool for comparing two full binaries.

Times depend on the CPU, storage, loaded modules, and cache state. A local median is not a guarantee for other systems. Use `--all --no-cache` for the broad cold path, or `-m` to isolate one collector.

## `--timing`

```sh
./target/release/omnifetch --timing --logo none
```

This prints per-module and stage times to stderr after the table. Use it to find a slow collector, then confirm the full-process change with the harness.
