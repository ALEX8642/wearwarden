# Task 1: tracing test results (2026-12-25, Windows 11 26300, main rig)

Verdict: **go**, with one gap to close in Task 8.

| Check | Result |
|---|---|
| Bytes within 5% | Pass after fix: 420,000,000 traced vs 420,000,010 counted (40 s run). Unfixed: +20% |
| Path of rewritten file, rename seen | Pass: 150 of 150 renames (5 min run) |
| Tracer under 5% of one core | Pass: 0.19% (5 min), 0.68% on the first run with small buffers |
| No lost events | Pass with 512 KB x 64-256 buffers. Defaults lost 36,552 |
| Counter sampling under 0.5% | Pass: 0.013% of one core, about 345 processes, 10 min |

The full 5-minute run was not repeated after the duplicate fix; Task 8's test covers it.

## What the tracer must do
- Drop a write that repeats the previous one on the same file object (offset and size), when the
  first had IOFlags 0 and the second did not: a fast-path attempt reissued.
- Ignore paging writes (IOFlags & 0x42): cache flushes of data already counted. Writes made only
  through memory mapping are therefore not seen.
- Use large buffers.

## Gap: files already open before the trace have no name
A parallel kernel trace (ferrisetw, private session name) delivered no events at all. To try next:
a system logger session, or listing the suspect process's open handles and matching file objects.
Until solved, long-held logs (the NVIDIA log case) show as unknown files.

## Seen on the test PC
- InventorySvc wrote about 1.4 GB into journal files of 32-61 KB in 5.5 minutes, and was gone from
  the next run. Probably set off by installing the build tools (inference).
- .NET native image compilation after the same install wrote hundreds of MB.
Both are short bursts that follow installs: a source of false alarms to tune for.
