<img src="assets/icon-256.png" width="72" align="right" alt="">

# WearWarden

[![CI](https://github.com/ALEX8642/wearwarden/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/ALEX8642/wearwarden/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/ALEX8642/wearwarden?include_prereleases&label=release)](https://github.com/ALEX8642/wearwarden/releases)
[![Downloads](https://img.shields.io/github/downloads/ALEX8642/wearwarden/total)](https://github.com/ALEX8642/wearwarden/releases)
[![Licence: MIT](https://img.shields.io/github/license/ALEX8642/wearwarden?label=licence)](LICENSE)

Warns when a program is silently wasting SSD writes on Windows.

> **Alpha.** It has run on very few PCs. Expect missed cases and the odd false alarm, and please
> [say so](https://github.com/ALEX8642/wearwarden/issues) when you see one.

## What it does

Watches every file write and adds it up per program. It speaks up when a program
- **keeps saving the same files again and again**: at least 2 GB in the last 24 hours the PC was on, with 50 MB
  or more in at least 6 of them. However long it has gone on, that never counts as normal;
- **does the same in short bursts, on most days**: at least 5 GB a day on 5 of the last 7 days.
  It cannot tell whether that is waste or work the program has to do, and the alert says so; or
- **writes far more than it usually does** on two days within a week. More than 50 GB in a day is reported at once. The alert lists the folders most of it went to.

Each alert also says whether it matters for your SSD: about how much of a typical 1 TB drive's rated life that writing
would use in a year. Much of the waste is no danger to the drive, but still worth reporting to whoever makes the program.

<p>
<img src="docs/images/alert.png" width="330" alt="An alert with sample data: overlay.exe keeps saving the same files again and again, with the files and buttons to mark it expected, snooze or report">
<img src="docs/images/top-writers.png" width="400" alt="Top writers with sample data: programs listed by how much they wrote in the last 7 days, and the share of an SSD's rated life that would use in a year">
</p>

## Similar tools

Several other Windows tools watch SSD writes, and one of them may suit you better. I missed them when I started this one.

| If you want to | Look at |
|---|---|
| See charts, history, drive health and estimated life | [DiskActivityMonitor](https://github.com/andrewtheart/DiskActivityMonitor) |
| Hear early about any program that writes a lot, with advice on what to do | [SSDGuard](https://github.com/coco08086/SSDGuard) |
| Watch live for fast rewriting of the same files | [SSD Guardian](https://github.com/vasyadiagnost/SSD-Guardian) |
| Slow down or stop a program that writes too much | [Dysk](https://github.com/bugourmet/dysk) |
| Check once for known driver bugs, with nothing left running | [writehawk](https://github.com/BiosSystem/writehawk) |
| Install something, forget it, and hear when a program keeps rewriting the same files, even slowly | WearWarden |

WearWarden's weak spots: it needs at least 6 hours to notice rewriting, or 5 days if it comes in short bursts, has no charts or drive health, and cannot stop a
program.

### Side by side

From 2026-12-29 to 31 I ran the first three and WearWarden 0.3.0 together on one Windows 11 virtual machine, each with its
default settings, next to programs that write in a known way. Shown is how long each took to alert.

| | WearWarden 0.3.0 | SSDGuard 1.7.0 | DiskActivityMonitor 1.4.26 | SSD Guardian 0.1.4 |
|---|---|---|---|---|
| Rewrites a small file, 450 MB an hour | 4.5 hours | 15 minutes | not in 25 hours | not in 25 hours |
| Rewrites a small file, 100 MB an hour | 19 hours | 15 minutes | not in 25 hours | not in 25 hours |
| Rewrites a small file once, 24 GB in 40 minutes | no alert, on purpose | under a minute | 9 minutes | no alert |
| Normal download, 6 GB | quiet | quiet | alert | quiet |
| Unpacking that download | quiet | 6 alerts | alert | quiet |
| The rest of 25 quiet hours | quiet | 1 alert, for Windows Defender | quiet | quiet |
| Processor time per hour | 6 seconds | 77 seconds | 35 seconds | 5 seconds |
| Memory of its own | 16 MB | 53 MB | 127 MB | 30 MB |
| Written to disk per hour | 0.5 MB | 0.4 MB | 19 MB | almost nothing |

**Why WearWarden ignores the 24 GB burst, and will go on doing so.** It looks for patterns that last. One such burst uses
about 0.004% of a typical 1 TB drive's rated life, and from outside it looks the same as work a program has to do now
and then, such as rebuilding its database. An alert would mostly be a false alarm. If it goes on past 50 GB in a day you
hear about it, and since 0.5.1 also if it comes back on most days. If you want to know about every burst, SSDGuard was the fastest.

Read this with care:
- It is one test on one virtual machine, by the maker of one of the tools. A virtual disk may affect some of them. I do not know why SSD
  Guardian stayed quiet.
- The other tools do things this did not test, such as charts, drive health and stopping a program.
- For SSDGuard I counted the alerts in its own history. I could not confirm that each one appeared on screen.
- "Alert" for the download means that the tool did what it says it does: it reports heavy writing of any kind.

None of them caught the slow cases, stayed quiet on normal use and was as light, so WearWarden goes on. If one does, I'll
consider retiring it and pointing to that one instead. The [list of known heavy writers](docs/known-heavy-writers.md)
stays either way.

The first table comes from reading their documentation, and for the first three some of their code, on 2026-12-29.

Made one of these and something here is wrong or unfair? Please [say so](https://github.com/ALEX8642/wearwarden/issues).

## Install

For 64-bit Windows 11. Get the installer from
[Releases](https://github.com/ALEX8642/wearwarden/releases). It needs an administrator.

It is not code-signed, because certificates cost money, so Windows warns about an unknown
publisher. The SHA-256 of each installer is on its release page; compare it with
`Get-FileHash` in PowerShell, or build it yourself.

Some antivirus scanners flag the installer because it is new and not code-signed. When checked on 2026-12-31, 4 scanners
on VirusTotal flagged 0.5.2, and BitDefender and Microsoft were not among them.
[See the current result](https://www.virustotal.com/gui/file/fdd6ae9e821e3123593cc4d26963ecd9d6ce48c44f7d4d6b607bf1b1875b8373).
If yours blocks it, please [tell me](https://github.com/ALEX8642/wearwarden/issues) which one and the name it gives.

From 0.4.0 on, the app says when there is a new version and the tray menu links to it. To have updates install by
themselves, tick "Install updates automatically" in the installer; you can run it again later to change that. The
service installs only packages signed with the project's own key, which is separate from code signing.

It takes at least 6 hours of use to notice rewriting, 5 days if it comes in short bursts, and a week to learn what is a normal amount. Uninstall it from Windows Settings like any other program.

## What it records, and what leaves your PC

- Daily write totals per program, kept 90 days, and which days were unusual; how much it rewrote in each of the last 24 hours of use; and on which
  of the last 7 days it rewrote 5 GB or more. These hold no file names. Only admins can read them. Alerts you have not answered are kept there too, with the paths of the
  files and folders they name, and so are the files you marked as expected and which known problems you were told about. To name files, the service sees the path of
  every file that is opened, and keeps the rest in memory only. File contents are never read.
- The community list and update check are downloads you can turn off.
- Reports are the only thing the app sends itself. Automatic ones, about its own errors, are off unless you say yes,
  and hold the error code, where in WearWarden's code it happened, the app version, your Windows
  build and a count. **Report a problem** adds what you type, the app's status and, if you turned it
  on, its debug log. None of these hold file paths or program names.
- **Send a report** on an alert is manual, one program at a time, and shows all of it first. It names the program and its
  files and folders, and needs no account. The last 50 reports sent stay in
  `%APPDATA%\WearWarden\reports`.
- Reports go through a small relay (`relay/`) to a private list only the maintainer reads. The relay
  uses your IP address to limit floods and does not put it in the report.
- **Discuss on GitHub** opens a GitHub page with the same details instead, as far as they fit in a link, and shows the exact text first.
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
- Rewriting below 2 GB in a day of use.
- Short bursts of less than 5 GB a day, or on fewer than 5 days a week. That is on purpose: it usually costs the drive little, and WearWarden cannot
  tell waste from work a program has to do now and then, such as rebuilding its database.
- A file written fewer than 20 times over in those 24 hours. A large file rewritten 15 times is not noticed,
  and the count starts again when the service does.
- A file that is emptied and then added to, over and over.
- A program that has written too much since the day you installed WearWarden looks normal to it, if it
  writes new files rather than the same ones.
- One unusual day below 50 GB, on purpose: it may be a large job. A new problem is therefore reported a day later, and
  a large job once a week is not reported at all.
- In its first week, volume alone alerts only above 50 GB in a day.

How it measures:
- It counts what programs write to files. What reaches the SSD differs: Windows can merge writes, and
  the drive adds its own.
- Writes made only through memory mapping, by Windows itself, or while the PC sleeps are not seen.
- Files whose name cannot be found, such as some opened before the service started, are left out.
- When Windows drops events, figures in alerts are shown as "at least".
- Log files that replace each other count as the same file.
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
Push a tag such as `v0.2.0`: GitHub builds the installer and makes a draft release. Attach
the installer's `.sig`, read it over and publish. A published release cannot be changed, so the `.sig` must be there first.
The workflow's summary lists which scanners on VirusTotal flag the installer (needs the secret `VT_API_KEY`). Update the
numbers under Install with them.

## Licence

Code: MIT (`LICENSE`). Community signatures: CC0 (`index/LICENSE`).

## Support

WearWarden is free and stays free. If it saved your SSD some writes, you can
[buy me a coffee](https://github.com/sponsors/ALEX8642). It will be converted into AI tokens.
