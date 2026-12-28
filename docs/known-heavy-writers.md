# Known heavy writers

Programs measured writing far more than they keep. Each entry is a measurement anyone can repeat,
not a verdict on the company.

## Rules
- Listed only after a full day of data. "Seen once" means one PC; a second PC makes it confirmed.
- The vendor is told when an entry is added. These are not security problems, so there is no waiting period.
- Writing a lot can be a choice rather than a mistake. The entry says what was measured, not why.
- Fixes stay on the page, marked with the version that fixed them.

## Each entry
Program, publisher and exact version; file written, its size, amount written and over how long;
Windows build and hardware; how to check it; what a user can do; status (seen once, confirmed,
reported to vendor, fixed in version X).

## Entries

### Intel Computing Improvement Program 2.4.11261
Status: **confirmed** on two systems, a laptop (2026-12-26) and a clean virtual machine (2026-12-28).
Report to Intel: to follow.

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
- **What it saves:** readings such as processor use, network traffic and the names of the busiest programs, every few
  seconds. The virtual machine's database (SQLite) held about 646,000 rows after a day, roughly 45 bytes each. The
  service made about 574,000 writes averaging 4 KB, the size of one database page. That fits saving a few small rows
  at a time, each save rewriting whole pages. We have not seen Intel's code, so the cause is our reading.
- **Where the files are:** `C:\Windows\System32\config\systemprofile\AppData\Local\Intel\SUR\QUEENCREEK\intermediate_data`
- **Check your PC, or repeat the test:** [runbook](intel-cip-runbook.md).
- **What it means:** about 4 TB a year at the laptop's rate, under 1 TB at the idle machine's. That alone will not wear
  out a modern SSD, but it is constant.
- **What you can do:** the program is optional. Uninstall "Intel(R) Computing Improvement Program" in Windows Settings,
  under Installed apps. Drivers do not need it, and on the laptop the writing stopped.

Found while testing WearWarden. The alphas do not flag it: alpha 3 ran beside it in the virtual machine all day and stayed
silent, because it writes steadily just below their limit. The rule being tested for the next version flags it after
21 hours when run over the same log.
