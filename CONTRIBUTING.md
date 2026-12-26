# Contributing

Open an issue before a large change. Before a pull request:

    cargo fmt --check
    cargo clippy --all-targets -- -D warnings
    cargo test

- Logic goes in `crates/core`, with a test. The service and tray stay thin Windows adapters.
- The service gets no networking code.
- `tools/rewriter` writes a 20 MB file 150 times (3 GB in all), for trying out rewrite alerts.
- Community signatures are CC0; code is MIT.
