# Known heavy writers

Programs that write far more than they keep. Our own entries are measurements anyone can repeat; those reported by a
user say so. None of it is a verdict on the company.

| Program | What it does | Status | Fixed in |
|---|---|---|---|
| [Intel Computing Improvement Program](#intel-computing-improvement-program-2411261) | Rewrites its databases about 80 times over each day | Confirmed and [reported to Intel](https://github.com/ALEX8642/wearwarden/issues/29), no answer yet | |
| [Filen](#filen-3055), cloud sync | Saves its whole list of files again every minute; more than 80 GB in 2 days for one user | [Reported by a user](https://github.com/ALEX8642/wearwarden/issues/25) and confirmed by Filen, which plans to solve it in its next desktop app | |
| [Windows notifications](#windows-notifications) | `svchost.exe` rewrites the notification database without a break while another app keeps asking Windows for your notifications: 57 to 73 GB an hour for one user | Cause [shown by a user](https://github.com/ALEX8642/wearwarden/issues/21), and by the makers of several apps. Open in Windows; [a second report](https://github.com/ALEX8642/wearwarden/issues/37) | In the apps: Smooth 0.7.2, DeskHalo 1.7.1, YASB 2.0.6 |
| [Brave](#brave) 1.101.68 | Saves its settings files again and again, more so with Sync on: at least 3.3 GB in 24 hours of use for one user | By design, mostly from Chromium, and [low priority at Brave](https://github.com/brave/brave-browser/issues/51489). [A fix for one part](https://github.com/brave/brave-core/pull/42688) is proposed | |
| [Firefox](#firefox-16202) | Saves your open tabs every 15 seconds | By design, and there is a setting | |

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
- Since 0.6.0, WearWarden tells you once if a program with a confirmed problem runs on your PC, and again
  when a version that fixes it is listed. That list is [`index/v3.json`](../index/v3.json). A problem counts as
  confirmed when we measured it or the maker confirmed it. Programs that are made this way are not in it as problems.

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

### Filen 3.0.55
Status: **confirmed by Filen**, 2026-12-31. [Issue #25](https://github.com/ALEX8642/wearwarden/issues/25). The amounts are from
the user who found it; we have not measured them.

Filen is a cloud sync and backup program. A WearWarden user with a great many small files in it saw it write more than
80 GB in 2 days, about 5 GB an hour, and asked Filen about it.

- **Cause:** the app keeps a record of everything it has synced. About once a minute it scans the synced folders, in case
  Windows did not report a change, and then saves the whole record again, even if nothing is different. This is what
  Filen's support told the user, and it fits
  [the code](https://github.com/FilenCloudDienste/filen-sync/blob/main/src/lib/state.ts), which is public: each save writes a complete new
  copy to a temporary file with a random name, then puts it in place of the old one.
- **Who is affected:** the more files and folders you sync, the more it writes each time.
- **Where the files are:** `%APPDATA%\@filen\desktop\sync\state\v2`
- **What you can do:** there is no setting for it. Filen suggests pausing syncs of folders that rarely change, and resuming them
  when you need them. A paused sync does not pick up changes.
- **Fix:** not in the current app, says Filen. It is working on a new desktop app that keeps the record in a database, and
  expects that to write only what changed. There is no date yet; Filen will announce it on [its blog](https://filen.io/hub).

**History**
- 2026-12-31: reported by a user, who had already told Filen
- 2026-12-31: Filen's answer, passed on by the user: the cause is known, and the next desktop app is meant to solve it

### Windows notifications
Status: **cause shown by a user's test**, 2027-01-01. [Issue #21](https://github.com/ALEX8642/wearwarden/issues/21),
[issue #37](https://github.com/ALEX8642/wearwarden/issues/37). We have not measured it ourselves: three PCs on Windows 11 builds 26300.10251
and 26300.10253 are quiet.

WearWarden names `svchost.exe`, because the Windows Push Notifications User Service does the writing. It writes because
another app keeps asking it for the list of your notifications (`GetNotificationsAsync`).

The user in #21 found that a custom taskbar, [Smooth](https://github.com/fursonek/smooth) 0.6.0, set it off, and measured the service with the same notifications waiting:

| Build 26300.10251 | Written by the service |
|---|---|
| Smooth 0.6.0 running, 10 seconds | 161 MB, about 57 GB an hour |
| Smooth closed, 10 seconds | 0 |
| Smooth 0.6.0 running again, 10 seconds | 204 MB, about 73 GB an hour |
| Smooth 0.7.2 running, 35 seconds | 0 |

- **What it came to:** the drive's own counter, which covers everything on the PC, rose from 52.3 to 55.4 TB between the first
  report and the fix. With Smooth updated, the whole drive was down to 0.8 GB an hour.
- **Cause:** for every waiting notification, each request makes Windows delete and write again the same 616 rows of settings, about 6 MB. Smooth 0.6.0
  asked whenever the database had changed, and its own request changed it, so it never stopped.
- **Other apps with the same problem:** [DeskHalo](https://github.com/consoleisrealistic/DeskHalo-dynamic-island-for-windows/issues/3) and
  [YASB](https://github.com/amnweb/yasb/issues/1007), which have changed it, and [Seelen UI](https://github.com/eythaann/Seelen-UI/issues/2125), where
  it is open. YASB's report was on build 26100, so it is not only Insider builds.
- **Where the files are:** `%LOCALAPPDATA%\Microsoft\Windows\Notifications`
- **What you can do:** close apps that show or mirror notifications, such as custom taskbars and "Dynamic Island" apps, one at a
  time, and see whether the writing stops. Then update that app, or turn off its notifications.
- **What does not help:** starting with a new notification database. It is quiet only until new notifications arrive.
- **Not known yet:** which app it is for the user in #37.

**History**
- 2026-12-31: first report, with measurements
- 2027-01-01: second report, from a WearWarden alert
- 2027-01-01: the first user finds the app that sets it off, and measures the version that solves it

### Brave
Status: **by design**, with parts that can be avoided. Reported by a user, 2027-01-01. [Issue #18](https://github.com/ALEX8642/wearwarden/issues/18). We have not measured it.
Brave 1.101.68 on Windows 11 build 26300.10253. Brave has had [an open issue about it](https://github.com/brave/brave-browser/issues/51489) since
2025-12-15, which names the same files.

| In 24 hours of use, one user | Size | Written |
|---|---|---|
| `Preferences` | 613 KB | 1.1 GB, about 1,800 times its size |
| `Local State` | 100 KB | 199 MB, about 2,000 times its size |
| `Network\TransportSecurity` | 921 KB | 53 MB |
| All that Brave rewrote | | at least 3.3 GB |

- **Why:** `Preferences` and `Local State` hold your settings, but also Brave's own notes, such as when it last synced. When one
  of them changes, the whole file is saved again. Brave's developers say so in the issue, and that
  [Chromium](https://issues.chromium.org/issues/41198599), which Brave is built on, has worked this way for years: after a power
  loss, all settings are old but fit together.
- **With Sync on it is more.** Brave [measured](https://github.com/brave/brave-browser/issues/51489) its idle browser (1.90.128, on Linux) in
  45-minute runs. With Sync on
  it saved `Preferences` 88 times and `Local State` 48 times; with Sync off `Local State` was saved 6 times and `Preferences` too
  little to be in the list. The user above had about 1,800 saves in 24 hours, if each save writes the whole file. We do not know
  whether they use Sync.
- **Two causes that are Brave's own, found by users:** it counts DNS requests and saves the count to `Local State` every 20 seconds
  ([proposed fix](https://github.com/brave/brave-core/pull/42688); the code is in 1.101.68), and with Sync on it
  [asks the server every 30 seconds](https://github.com/brave/brave-browser/issues/62799) and then writes
  `Web Data`, `Login Data` and `Nigori.bin`, even when nothing is new.
- **What it means:** about 1.2 TB a year at that rate. That alone will not wear out a modern SSD.
- **What you can do:** if you use Sync and can do without it, turn it off. We have not tested how much that saves.

**History**
- 2025-12-15: reported to Brave, by someone else
- 2026-06-11: Brave gives it a low priority, and is open to patches
- 2026-12-14: a user proposes a fix for the DNS count
- 2027-01-01: the first figures with file names from a WearWarden alert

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
