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
Status: **seen once**, 2026-12-26. Not yet answered by Intel.

An optional program that collects usage data for Intel. It can arrive with Intel Driver & Support Assistant.
Its service, `esrv_svc.exe` (signed by Intel Corporation), saves to small databases and rewrites them all day.

| In 24 hours | Size | Written |
|---|---|---|
| `w-000011.db` | 96.9 MB | 7.98 GB, 82 times its size |
| `w-000012.db` | 45.4 MB | at least 2.81 GB, 62 times its size |
| All of `esrv_svc.exe` | | 11.5 GB, of which at least 10.6 GB was rewriting |

- **PC:** a laptop with a Core Ultra X7 358H, 32 GB of memory and Windows 11 build 26300, in ordinary use and
  partly in standby. The next program rewrote 0.6 GB in the same day.
- **How it was measured:** with `tools/churn`, which adds up every file write Windows reports. It lost some events, so
  the rewriting is a minimum. These are writes programs asked for; the drive's own count can differ.
- **Where the files are:** `C:\Windows\System32\config\systemprofile\AppData\Local\Intel\SUR\QUEENCREEK\intermediate_data`
- **Check your PC:** Task Manager, Details tab, add the column "I/O write bytes" and look for `esrv_svc.exe`.
- **What it means:** about 4 TB a year at that rate. That alone will not wear out a modern SSD, but it is constant.
- **What you can do:** the program is optional. Uninstall "Intel(R) Computing Improvement Program" in Windows Settings,
  under Installed apps. Drivers do not need it, and on this PC the writing stopped.

Found while testing WearWarden. The alpha did not flag it, because it writes steadily just below the alpha's limit; the
next version is being changed to catch exactly this.
