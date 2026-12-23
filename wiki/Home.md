# SigmaOS-stdbuf

`SigmaOS-stdbuf` is a byte-faithful Rust port of the `stdbuf(1)`
command from GNU coreutils 9.4: run COMMAND with modified buffering
operations for its standard streams.

## What it does

`stdbuf OPTION... COMMAND`

One crate builds **two artifacts**:

- **`stdbuf`** (bin) — parses `-i/--input`, `-o/--output`,
  `-e/--error` MODE arguments, exports `_STDBUF_{I,O,E}` and a
  `LD_PRELOAD` entry via `putenv`, then `execvp`s the command.
- **`libstdbuf.so`** (cdylib, `crate-type = ["cdylib","rlib"]`,
  lib name `stdbuf`) — the preloaded shared object. Its
  `.init_array` constructor reads `_STDBUF_E/_I/_O` (in that order)
  and calls `setvbuf` with a malloc'd buffer for `_IOFBF`, or
  `_IOLBF`/`_IONBF` for `L`/`0` modes — SigmaOS-native implementation of
  `src/libstdbuf.c`.

Supported surface:

- **MODE parsing** — gnulib `xstrtoumax` base-10 port with the
  `"EGkKMPQRTYZ0"` suffix set: `K`/`KB`/`KiB`/`M`/`G`/`T`/`P`/`E`/
  `Z`/`Y`/`R`/`Q`, bare-suffix `=1` scaling, `B`/`iB`/`D`
  second-suffix base switching, overflow → `EOVERFLOW`,
  invalid-suffix-with-overflow → `ERANGE`, exact errno-sensitive
  `invalid mode ‘x’[: reason]` diagnostics.
- **`-i L` rejection** — `line buffering stdin is meaningless`.
- **Library search** — `libstdbuf.so` located via the same order as
  GNU: directory of `argv[0]` (or `/proc/self/exe` real path, or
  PATH search), then libexecdir (`/usr/libexec/sigmaos`), then the
  bare name; `LD_PRELOAD` is prepended to any existing value.
- **CLI** — `getopt_long("+i:o:e:")` POSIX-ordering emulation,
  unique-prefix long options, ambiguity / `requires an argument` /
  `doesn't allow an argument` diagnostics, `missing operand` and
  `you must specify a buffering mode option` errors, exit statuses
  125/126/127, GNU 9.4 `--help`/`--version` text.
- **Preload lib diagnostics** — `invalid buffering mode %s for
  %s`, `failed to allocate a %ju byte stdio buffer`, `could not set
  buffering of %s to mode %s` on stderr before stdio is touched.

## Verification

Differential-tested byte-identical vs GNU stdbuf 9.4: 46-case
option matrix plus a 500-case randomized fuzzer — all
stdout/stderr/exit-status identical (modulo the `LD_PRELOAD` path,
which legitimately differs). End-to-end buffering verified with a
compiled stdio probe: `-o0` unbuffered, `-o4096` fully buffered,
`-oL` line buffered all behave identically to GNU.

## Build

```sh
cargo build        # target/debug/stdbuf + target/debug/libstdbuf.so
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

For an installed layout place `libstdbuf.so` in the libexec dir so
the binary's search order finds it (same convention as the
reference implementation).
