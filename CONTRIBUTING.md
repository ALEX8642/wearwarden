# Contributing

Open an issue before a large change. Before a pull request:

    cargo fmt --check
    cargo clippy --all-targets -- -D warnings
    cargo test

- Logic goes in `crates/core`, with a test. The service and tray stay thin Windows adapters.
- The service gets no networking code.
- `tools/rewriter <dir> 210 120` rewrites a 20 MB file for 7 hours, which should raise one alert.
- Community signatures are CC0; code is MIT.
