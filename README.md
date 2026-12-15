# SigmaOS-stdbuf

stdbuf(1)-compatible stdio buffering setup

Part of the SigmaOS multi-repository component ecosystem.

Builds two artifacts from one crate:

- `stdbuf` — the command-line driver (adjusts `_STDBUF_{I,O,E}` and
  `LD_PRELOAD`, then `execvp`s the target command)
- `libstdbuf.so` — the LD_PRELOAD shared object whose constructor
  applies the requested `setvbuf` modes to stdin/stdout/stderr

## Build & Test

```sh
cargo build        # produces target/debug/stdbuf + libstdbuf.so
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

For an installed layout, place `libstdbuf.so` in the libexec dir
(`/usr/libexec/sigmaos/` by default convention) next to the binary
search path — `stdbuf` locates it via the same search order as the
reference implementation (binary dir, then libexecdir, then system).

## License

GPL-3.0-or-later — see [LICENSE](LICENSE).
