# Known heavy writers

Programs that write far more than they keep. Our own entries are measurements anyone can repeat; those reported by a
user say so. None of it is a verdict on the company.

| Program | What it does | Status | Fixed in |
|---|---|---|---|
| [Intel Computing Improvement Program](#intel-computing-improvement-program-2411261) | Rewrites its databases about 80 times over each day | Confirmed and [reported to Intel](https://github.com/ALEX8642/wearwarden/issues/29), no answer yet | |
| [Filen](#filen), cloud sync | About 5 GB an hour for one user | [Reported by a user](https://github.com/ALEX8642/wearwarden/issues/25), who says Filen is working on a fix | |
| [Firefox](#firefox-162002) | Saves your open tabs every 15 seconds | By design, and there is a setting | |

Found another one? [Open an issue](https://github.com/ALEX8642/wearwarden/issues/new), or use "Send a report" in a WearWarden alert, which needs no account.

## Rules
- Each program with an open problem has an issue, where measurements, reports and answers are collected. This page is the
  summary.
- Listed only after a full day of data. "Seen once" means one PC; a second PC makes it confirmed.
  "Test only" means made-up use for less than a day: it shows how the program writes, not how much it writes for you.
- The vendor is told when an entry is added. These are not security problems, so there is no waiting period.
- Writing a lot can be a choice rather than a mistake. The entry says what was measured, not why.
- "Reported by a user" means nobody else has measured it yet, and the figures are theirs.
- "Fixed" means that someone measured the new version, not only that a fix was announced. Fixed programs stay on the page,
  marked with the version that fixed them.
- From the version after 0.5.2, WearWarden tells you once if a program with a confirmed problem runs on your PC, and again
  when a version that fixes it is listed. That list is [`index/v3.json`](../index/v3.json). Programs that are only reported
  by a user, or that are made this way, are not in it as problems.

## Each entry
Program, publisher and exact version; file written, its size, amount written and over how long;
Windows build and hardware; how to check it; what a user can do; status (seen once, confirmed,
reported to vendor, fixed in version X, by design); its history, with dates.

## Entries

### Intel Computing Improvement Program 2.4.11261
Status: **confirmed** on two systems, a laptop (2026-12-26) and a clean virtual machine (2026-12-28).
[Reported to Intel](https://community.intel.com/t/computing-improvement-program-esrv-svc-exe-rewrites-its-databases-about-80-times-over-each-day/147201)
on 2026-12-28; no answer yet. [Issue #29](https://github.com/ALEX8642/wearwarden/issues/29).

An optional program that collects usage data for Intel. It can arrive with Intel Driver & Support Assistant.
Its service, `esrv_svc.exe` (signed by Intel Corporation), saves to small databases and rewrites them all day.

| In 24 hours | Size | Written |
|---|---|---|
| **Laptop, in ordinary use** | | |
| `w-000011.db` | 96.9 MB | 7.98 GB, 82 times its size |
| `w-000012.db` | 45.4 MB | at least 2.81 GB, 62 times its size |
| All of `esrv_svc.exe` | | 11.5 GB, of which at least 10.6 GB was rewriting |
| **Virtual machine, almost idle** | | |
| `w-000000.db` | 28.8 MB | 2.32 GB, 80 times its size |

- **Laptop:** Core Ultra X7 358H, 32 GB of memory, Windows 11 build 26300, partly in standby. The next program rewrote
  0.6 GB in the same day.
- **Virtual machine:** new Windows 11 build 26300 on a Core i9-13900H, with no network, so the program could not
  reach Intel. Writing stayed near 100 MB an hour all day, with nobody using it.
- **How it was measured:** with `tools/churn`, which adds up every file write Windows reports. On the laptop it lost
  some events, so the rewriting there is a minimum. In the virtual machine it lost none, and Windows' own counter for
  the process agreed (2.34 GB, read a few minutes later). These are writes programs asked for; the drive's own count
  can differ.
- **What it saves:** processor use and frequency, network and disk traffic, and the busiest programs, every few seconds.
  It also records every program that starts, with its full command line and the Windows account ID it ran under. Intel's
  [own description](https://www.intel.com/content/www/us/en/support/topics/idsa-cip.html) mentions how often and how long
  programs are used, not command lines or account IDs. This is what is stored on the PC; with the network off, we did not
  see what gets sent.
- **Why so much writing:** after a day the virtual machine's database (SQLite) held about 646,000 rows, roughly 45 bytes
  each. The service made about 574,000 writes averaging 4 KB, the size of one database page. That fits saving a few small
  rows at a time, each save rewriting whole pages. We have not seen Intel's code, so the cause is our reading.
- **Most of it is avoidable.** We saved the same rows into the same database layout in bigger batches:

  | Same rows, same 28.8 MB file | Written |
  |---|---|
  | Intel's service, as measured | 2,315 MB |
  | Saved once a second | 440 MB |
  | Saved once a minute | 68 MB, 97% less |
  | Saved every 10 minutes | 34 MB, 98.5% less |

  The cost is losing up to that much data if the PC loses power.
- **Where the files are:** `C:\Windows\System32\config\systemprofile\AppData\Local\Intel\SUR\QUEENCREEK\intermediate_data`
- **Check your PC, or repeat the test:** [runbook](intel-cip-runbook.md).
- **What it means:** about 4 TB a year at the laptop's rate, under 1 TB at the idle machine's. That alone will not wear
  out a modern SSD, but it is constant.
- **What you can do:** the program is optional. Uninstall "Intel(R) Computing Improvement Program" in Windows Settings,
  under Installed apps. Drivers do not need it, and on the laptop the writing stopped.

Found while testing WearWarden. Alphas 1 to 3 do not flag it: alpha 3 ran beside it in the virtual machine all day and stayed
silent, because it writes steadily just below their limit. Alpha 4 has a new rule. Running live in the same
virtual machine it flagged the program on 2026-12-29, after 22 hours of data: 2.02 GB rewritten into one 56 MB file.
`tools/churn`, counting separately over the same hours, came to 2.04 GB.

**History**
- 2026-12-26: measured on the laptop
- 2026-12-28: confirmed in the virtual machine, and reported to Intel

### Filen
Status: **reported by a user**, 2026-12-31. [Issue #25](https://github.com/ALEX8642/wearwarden/issues/25). We have not measured it.

Filen is a cloud sync and backup program. A WearWarden user saw it write more than 80 GB in 2 days, about 5 GB an hour,
with a great many small files being synced. They write that Filen's support confirmed the cause, rewriting database files every
minute while checking for changes, and is working on a fix. Which version and which files is still open.

**History**
- 2026-12-31: reported by a user, who had already told Filen

### Firefox 162.0.2
Status: **by design**, and there is a setting. Test only: one virtual machine, 2026-12-28.

Firefox saves your open tabs every 15 seconds while you browse, so they can come back after a crash. Each save writes the
whole list again. Its history database is also rewritten as pages are opened.

- **The test:** two copies of Firefox side by side, each with 41 made-up tabs, one of them changing every 20 seconds for
  17 hours, with no breaks. That is more than most people do, so these are not figures for ordinary use.

  | In 17 hours, normal settings | Size | Written |
  |---|---|---|
  | `recovery.jsonlz4` (tabs) | 0.7 MB | 2.1 GB |
  | `places.sqlite-wal` (history) | 2.5 MB | 1.5 GB |

- **What you can do:** in `about:config`, set `browser.sessionstore.interval` to `60000`, which saves once a minute. The
  second copy had this, and wrote about a third as much to the tabs file (194 MB against 586 MB in the first 6 hours). It
  made no difference to the history file.
- **What that costs:** after a crash, up to a minute of changes to your tabs is lost instead of 15 seconds.
- **Which files:** `sessionstore-backups\recovery.jsonlz4` and `places.sqlite-wal` in your Firefox profile folder.
