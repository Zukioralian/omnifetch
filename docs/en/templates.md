# Templates

[Русский](../ru/templates.md) | [README](../../README.md)

Templates in `[format]` replace a module's displayed value. They don't change the measurements collected by the module. Variable names belong to the current module: `{name}` in `cpu` and `{name}` in `os` refer to different values.

## A complete example

From the repository root, with `omnifetch` on `PATH`:

```sh
cat > /tmp/omnifetch-template.toml <<'EOF'
logo = none
modules = [title, os, cpu, gpu, memory, disk]

[format]
title = "{user}@{host}"
os = "{name} {arch}"
cpu = "{name:remove('(R)'):remove('(TM)')} ({cores} cores){?freq} @ {freq}{?}"
gpu = "{name}{?driver} ({driver}){?}{/driver} (driver unavailable){/}"
memory = "{used:gib} / {total:gib} {bar:20:=:-} {pct}%"
disk = "{mount}: {used} / {total} ({pct}%)"
EOF
omnifetch --config /tmp/omnifetch-template.toml --check-config
omnifetch --config /tmp/omnifetch-template.toml
```

The example uses the project's TOML subset, which accepts bare module IDs. `[format] command` is an exception: its value is a shell command, not a template. `separator`, `break`, and `colors` ignore format templates.

## Expressions and pipelines

Text outside `{...}` prints unchanged. Inside braces, a variable resolves to its string value. Ordinary expressions allow surrounding whitespace. Unknown bare names print literally, without braces, rather than becoming empty strings. So an unknown `{missing}` prints `missing`, and `{missing:default('N/A')}` doesn't produce `N/A`.

These forms apply the same filters, in order:

```text
{name:remove('(R)'):upper:trunc(30)}
{name | remove('(R)') | upper | trunc(30)}
{trunc(upper(remove(name, '(R)')), 30)}
```

Use either `:` or `|` for a pipeline. A top-level `|` makes the whole expression a pipe-separated pipeline; don't mix both separators at the same level. Function calls can nest in their first argument. Filter parameters such as replacement text are literals, not additional variable expressions.

Single or double quotes protect separators inside arguments:

```text
{name:replace('a:b', 'x|y')}
{date('%a, %H:%M:%S')}
```

There is no general `{{...}}` brace escape. A brace needed as text can be a quoted argument, for example `{name:replace('(', '{')}`. A quoted primary expression keeps its quotes in the output instead of acting as a bare string literal. Use plain text outside braces for fixed labels.

## Filters and call forms

Each filter also has a call form. For example, `{used:gib}` equals `{gib(used)}`, and `{name:replace('old','new')}` equals `{replace(name,'old','new')}`.

| Filter | Effect |
| --- | --- |
| `upper`, `uppercase` | Uppercase the input |
| `lower`, `lowercase` | Lowercase the input |
| `title`, `capitalize` | Uppercase each word's first character; normalize whitespace; leave the rest of each word unchanged |
| `trim` | Remove leading and trailing whitespace |
| `trunc(N)`, `truncate(N)` | If longer than N characters, keep N-1 characters and append `…`; N=0 produces `…` |
| `remove('text')` | Remove all occurrences of the literal text |
| `replace('old','new')` | Replace all occurrences |
| `default('text')` | Use the fallback only for an empty input |
| `pad_left(N)`, `pad_right(N)` | Pad with spaces to N characters; never shorten the input |
| `round(N)` | Format a plain number with N decimal places |
| `gib`, `mib`, `kib` | Convert a size to binary GiB, MiB, or KiB |
| `gb`, `mb`, `kb` | Follow `[units] binary_prefix`: binary under `iec`, decimal under `si` |
| `raw`, `bytes`, `b` | Convert a size to a rounded, nonnegative byte count |
| `human` | Format a size with the configured automatic unit |
| `bar`, `bar_color` | Draw a bar using the current module's `pct`, not the pipeline input |

`trunc`, `truncate`, `remove`, `replace`, `default`, `pad_left`, `pad_right`, and `round` require lowercase names. The other filter names are case-insensitive. Built-in primary functions and color tokens use the spellings shown here.

Numeric arguments are nonnegative integers. Padding and bar width are capped at 4096; `round` is capped at 64 decimal places. A `replace` stage that would grow its result beyond 64 KiB is skipped. Padding and truncation count Unicode characters, not terminal display columns.

Size filters accept numeric byte counts and sizes such as `3.37 GiB`. Without `[units] ndigits`, `gib` uses two decimal places, `mib` one, and `kib` none. `[units] ndigits` and `space_before_unit` also affect fixed-unit output. `round` expects a plain numeric string, so `{pct:round(1)}` works when `pct` contains a number without `%`.

## Bars

```text
{bar}
{b}
{bar_color}
{bar:20}
{bar:20:=:-}
{bar(20, '=', '-')}
{bar_color(20)}
```

Bare `{b}` is a bar alias, but `b` as a filter or function means bytes. Bars always read the module variable `pct`; they use zero when it's absent or not numeric. `{used + 2 GiB | bar}` still draws the original `pct`.

The checker accepts `bar` with no arguments, width only, or width plus both fill and empty strings. `bar_color` accepts no arguments or width only. Width in a call is a literal integer, not a percentage input. Both forms include square brackets.

Defaults come from `[bar]`:

```toml
[bar]
width = 16
fill = "■"
empty = " "
yellow_at = 60
red_at = 85
mono = false
```

`bar_color` is green below `yellow_at`, yellow from `yellow_at` through `red_at`, and red above `red_at`. `mono = true` removes its color codes.

## Conditional blocks

```text
{name}{?driver} ({driver}){?}
{name}{/driver} (driver unavailable){/}
{?name}{name}{?driver} / {driver}{?}{?}
```

`{?var}...{?}` emits its body when the module supplies a nonempty `var`. `{/var}...{/}` emits its body when `var` is absent or empty. A space, `0`, and `false` are all nonempty strings. Conditions don't parse booleans or compare numbers.

Markers must match exactly, without spaces inside the braces. Names contain ASCII letters, digits, or underscores, and may begin with a digit, as in `{?1m}`. Filters, arithmetic, and function calls aren't allowed in markers. Conditions inspect module variables, not built-in tokens: `{?red}` doesn't test whether red color output is available.

Blocks can nest to 64 levels, including mixed positive and negative blocks. Each close must match the innermost block's kind. There is no `else` token; paired positive and negative blocks express the two branches. Expressions in hidden blocks aren't evaluated.

The checker rejects unmatched markers and excessive nesting. At runtime, malformed conditional structures fall back to ordinary rendering, so their marker text can appear in the output. They don't reliably hide text.

## Arithmetic and random ranges

```text
{used + 2 GiB}
{used - 500 MiB}
{used * 2}
{used / 2}
{used + 5%}
{pct + 5%}
{used + 2..4 GiB}
{10..20}
{2..4 GiB}
```

An arithmetic expression has one operator (`+`, `-`, `*`, `/`). The left operand is a module variable or numeric literal; the right operand is a numeric literal, optionally with a unit or a random range. Variable-to-variable operations, operator precedence, and general arithmetic parentheses aren't supported. Spaces around operators avoid ambiguity with ordinary text such as `Wi-Fi`.

Byte arithmetic returns a formatted size and clamps negative results to zero. For a byte value, `+ 5%` and `- 5%` add or subtract five percent of the module's `total`, or of the left value when `total` is unavailable. `* 5%` multiplies by 0.05; `/ 5%` divides by 0.05.

For a percentage value, `+ 5%` adds five percentage points and clamps the result between 0 and 100. Plain numeric arithmetic returns a number with at most two decimal places. Unitless ranges added to a size inherit its original unit. These expressions change only the displayed value, not `pct`, the bars, or the underlying metrics.

Supported size units are `B`, `bytes`, `KiB`, `MiB`, `GiB`, `TiB`, and `K`/`KB`, `M`/`MB`, `G`/`GB`, `T`/`TB`, ignoring case. Explicit `iB` units are always binary; the other prefixes follow `[units] binary_prefix`.

Standalone ranges produce one decimal place without a unit, or two with a unit. The range generator uses a CPU timing value and isn't suitable for security-sensitive randomness. The checker accepts percentage ranges such as `{pct + 2..5%}` and the `byte` unit, but the runtime renders those expressions as literal text. For arithmetic ranges, use numeric endpoints and the `B` or `bytes` unit.

## Colors, environment, and date

Color tokens are `{black}`, `{red}`, `{green}`, `{yellow}`, `{blue}`, `{magenta}`, `{cyan}`, and `{white}`. Bright forms are `bright_red`, `bright_green`, `bright_yellow`, `bright_blue`, `bright_magenta`, `bright_cyan`, and `bright_white`; `gray` and `grey` select bright black. `{bold}` enables bold, and `{reset}` resets attributes.

```toml
[format]
memory = "{cyan}{used}{reset} / {total}"
custom = "{env(USER)} | {date('%Y-%m-%d')} {time('%H:%M')}"
```

`env(NAME)` reads an environment variable and returns an empty string if it's unset. `date(format)` and `time(format)` are equivalent local-time functions using the platform's `strftime` format codes. These are primary functions, not pipeline filters. With `--privacy`, `USER`, `LOGNAME`, and `HOSTNAME` become `***`, `HOME` becomes `~`, and other environment values pass through privacy scrubbing.

## Validation

```sh
omnifetch --config /tmp/omnifetch-template.toml --check-config
```

Validation doesn't collect module data. It checks braces, parentheses, quotes, function names, argument counts, numeric parameters, and conditional balance. Errors include a template byte position. Unknown variables generate warnings for modules whose variable sets are known; optional variables can still be absent at runtime. Warnings keep exit status 0, while errors return 1.

The renderer is more permissive than the checker: unknown filters leave the input unchanged, and invalid arithmetic can print as literal text. A successful render isn't a substitute for `--check-config`. Template variables come from the selected module's collector; `--check-config` warns about names that a known collector never supplies. Preset files can carry the same templates, as described in [Presets](presets.md).
