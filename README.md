# WearWarden

Warns when a program is silently wasting SSD writes on Windows.

**Status:** early development. It runs and alerts; it has not had a long soak or a public release.

## What it does

Watches how much each program writes, learns what is normal for it, and speaks up when it is far
above that or rewriting the same files over and over. When something looks off it traces that
program's file writes for up to 10 minutes to see which files.

## What it records, and what leaves your PC

- Daily write totals per program, kept 90 days, readable only by admins. Alerts you
  have not answered are kept there too, with the paths of the files they name. File contents are never read.
- The community list and update check are downloads you can turn off.
- Error reports are the only thing the app sends itself. Automatic ones are off unless you say yes,
  and hold the error code, where in WearWarden's code it happened, the app version, your Windows
  build and a count. **Report a problem** adds what you type, the app's status and, if you turned it
  on, its debug log. None hold file paths or program names. Copies stay in
  `%APPDATA%\WearWarden\reports`.
- Sharing a signature is manual, one program at a time, and shows the exact text first.
  **A GitHub submission is public and linked to your account.**

## Limits

- The write totals Windows reports include network and device I/O, so a number is not SSD wear.
- Writes made only through memory mapping are not seen by the trace.
- A burst shorter than a minute or two may be noticed but not traced to files.
- Unsigned programs cannot be shared or excluded.
- The drive's lifetime write counter is read from NVMe system drives only.

- Design: `docs/superpowers/specs/`
- Plan: `docs/superpowers/plans/`
- Roadmap: [ROADMAP.md](ROADMAP.md) · Contributing: [CONTRIBUTING.md](CONTRIBUTING.md) · Security: [SECURITY.md](SECURITY.md)

## Developing

    cargo fmt --check
    cargo clippy --all-targets -- -D warnings
    cargo test

On Windows, the service tests need an elevated prompt. Installer: `cargo build --release`, then
`ISCC installer\\wearwarden.iss`.

## Releasing

Signing is done by the owner on their own machine (`crates/core/examples/release_sign.rs`).
Build releases with `WEARWARDEN_UPDATE_KEY` set to the public key; without it, silent updates
are refused. Attach the installer and its `.sig` to the GitHub release.

## Licence

Code: MIT (`LICENSE`). Community signatures: CC0 (`index/LICENSE`).
