# writewatch (working name): design

Status: DRAFT, awaiting approval (2026-12-24)

## Why
Apps can waste SSD life and CPU silently, e.g. reports of the NVIDIA App overlay repeatedly
rebuilding its screenshot index. Users don't look, so they don't find out.

## Goals
- Warn when an app's writes are far above normal for that app, or look like pointless rewrites.
- Learn each app's normal locally; let users benefit from others' numbers.
- Be quiet: every alert is explainable in one sentence.

## Non-goals (v1)
CPU/RAM/GPU alerts, wasted-CPU reporting (later), Linux/macOS, machine learning,
killing or throttling processes, a server.

## Anti-goals
Cries wolf; becomes a resource hog; reveals what a user has installed.

## Approaches
- A. Poll per-process I/O totals: light, but no file names and counts all I/O.
- B. Trace all file writes (ETW) all the time: full detail, needs admin, heavy.
- C. A always, B briefly for a suspect app. **Chosen**, in Rust (ferrisetw for ETW).
  Weakness: can miss a one-off short burst.

## How it works
1. **Watch:** a service samples per-process write totals each minute and keeps daily totals per app.
2. **Suspect** (starting values, to be tuned): after 7 days of history, today > 5x typical and > 1 GB;
   or > 5x the community busy day and > 1 GB; or > 50 GB in a day regardless.
3. **Inspect:** trace that app's file writes for up to 10 minutes. Flag rewriting when bytes
   written to a file exceed 20x its size. Writes to a temp file renamed over a target count
   against the target.
4. **Alert:** tray notification with app, amount, normal, files; Details / Expected / Snooze.
   The drive's own total-writes counter is shown for context. Traced writes are not the same
   as physical SSD writes (caching), and the UI must not claim they are.

## Parts
- **Service** (elevated): sampling, tracing, local store. **No network access in its code.**
- **Tray app** (normal user): alerts, settings, share, downloading the index.
- Link between them: local named pipe, restricted to the installing user and admins,
  accepting a small fixed set of requests.
- **Index:** signature files in the public repo.

## Signature
App name, code-signing publisher, app version, typical and busy daily writes (rounded to
coarse buckets), generalised write locations, rewrite ratio bucket.

## Privacy requirements
- Default: nothing about the PC leaves it. No telemetry, accounts or machine ID.
- The whole index is downloaded, so the host never learns which apps a user has.
- Download can be turned off.
- Sharing is manual, one app at a time, never a list of installed apps.
- Only apps signed by a recognised publisher can be shared. Unsigned or private tools cannot.
- Paths are built from an allow-list: known folder tokens, the vendor's folder, the file
  extension. Everything else becomes `*`. No file names, user names, dates or hardware IDs.
- The exact text to be sent is shown first.
- **Limit:** a GitHub submission is public under the submitter's account. The app says so
  plainly before opening it. Anonymous submission needs a relay server: not in v1.
- Local history holds paths: readable only by the user and admins, kept 90 days, one-click delete.
- File contents are never read.

## Security requirements
- The index is data only: no commands, scripts or regular expressions. Strict size-limited parsing.
- Community data can raise an alert, never silence one, so a poisoned entry cannot hide an app.
  Cost: community "this is normal" numbers do not reduce false alarms in v1.
- Index changes are reviewed before merge; low "normal" numbers could cause false alarms.
- Signed releases; no self-updating of the elevated service in v1.

## Constraints and testing
Windows 10/11. Signature, rule and path-scrubbing logic is platform-independent and unit
tested, including tests that fail if a user name or file name survives scrubbing.
Sampling and tracing need testing on a real Windows PC with admin rights.
A test program that rewrites one file in a loop reproduces the failure safely.

## Left to the builder
UI toolkit, storage format, index file layout, installer.
