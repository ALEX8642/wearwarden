<img src="assets/icon-256.png" width="72" align="right" alt="">

# WearWarden

Warns when a program is silently wasting SSD writes on Windows.

> **Alpha.** It has run on very few PCs. Expect missed cases and the odd false alarm, and please
> [say so](https://github.com/ALEX8642/wearwarden/issues) when you see one.

## What it does

Watches how much each program writes, learns what is normal for it, and speaks up when it is far
above that or rewriting the same files over and over. When something looks off it traces that
program's file writes for up to 10 minutes to see which files.

<p>
<img src="docs/images/alert.png" width="330" alt="An alert with sample data: overlay.exe wrote 61.4 GB today, with the files it kept rewriting and buttons to mark it expected, snooze, ignore or share">
<img src="docs/images/top-writers.png" width="400" alt="Top writers with sample data: programs listed by how much they wrote in the last 7 days">
</p>

## Install

For 64-bit Windows 11. Get the installer from
[Releases](https://github.com/ALEX8642/wearwarden/releases). It needs an administrator.

It is not code-signed, because certificates cost money, so Windows warns about an unknown
publisher. The SHA-256 of each installer is on its release page; compare it with
`Get-FileHash` in PowerShell, or build it yourself. Alphas are not announced in the app, so check
the releases page for new ones.

The first days are quiet while it learns. Uninstall it from Windows Settings like any other program.

## What it records, and what leaves your PC

- Daily write totals per program, kept 90 days, readable only by admins. Alerts you
  have not answered are kept there too, with the paths of the files they name. File contents are never read.
- The community list and update check are downloads you can turn off.
- Error reports are the only thing the app sends itself. Automatic ones are off unless you say yes,
  and hold the error code, where in WearWarden's code it happened, the app version, your Windows
  build and a count. **Report a problem** adds what you type, the app's status and, if you turned it
  on, its debug log. None hold file paths or program names. Copies stay in
  `%APPDATA%\WearWarden\reports`.
- Reports go through a small relay (`relay/`) to a private list only the maintainer reads. The relay
  uses your IP address to limit floods and does not put it in the report.
- Sharing a signature is manual, one program at a time, and shows the exact text first.
  **A GitHub submission is public and linked to your account.**

The whole of it: [PRIVACY.md](PRIVACY.md), which the installer also shows.

## Code signing policy

Releases are not code-signed yet. The plan is free code signing provided by
[SignPath.io](https://signpath.io), with a certificate by
[SignPath Foundation](https://signpath.org); this project has not been accepted there yet.

- Committers, reviewers and approvers: [ALEX8642](https://github.com/ALEX8642). Every release is
  approved by hand, and changes from anyone else are reviewed before they are merged.
- Installers are built by GitHub Actions from a tag in this repository
  ([release.yml](.github/workflows/release.yml)). The first alpha was built by hand.
- Privacy policy: [PRIVACY.md](PRIVACY.md).

## Limits

What it misses today:
- A program that has written too much since the day you installed WearWarden looks normal to it,
  unless it is caught rewriting files.
- Rewriting below roughly 14 GB a day is usually not flagged. Watching every write, cheaply, is the
  next big change; see the [roadmap](ROADMAP.md).
- In its first week, volume alone alerts only above 50 GB in a day.

How it measures:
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
`ISCC installer\wearwarden.iss`.

## Releasing

Signing is done by the owner on their own machine (`crates/core/examples/release_sign.rs`).
Set the repository variable `UPDATE_KEY` to the public key; without it, silent updates are refused.
Push a tag such as `v0.1.0-alpha.2`: GitHub builds the installer and makes a draft release. Attach
the installer's `.sig`, read it over and publish.

## Licence

Code: MIT (`LICENSE`). Community signatures: CC0 (`index/LICENSE`).
