# Watch every write: implementation plan

**Goal:** catch steady, pointless rewriting within a day of use, by watching every file write all the time.

**Spec:** `docs/superpowers/specs/2026-12-27-watch-every-write-design.md`. Built in one session, test first, on branch
`watch-every-write`; reviewed by several fresh reviewers before the pull request is merged.

## Constraints
- Rule: 2 GB rewritten in the last 24 awake hours, with at least 50 MB in each of 6 of them. A file counts once it was
  written more than 20 times its size.
- Under 1% of one core, under 50 MB at peak, nothing new uploaded, no networking in the service.
- Paths reach the disk only in alerts and for files the user called expected.
- Losing events may only make a program look better.

## Tasks
1. **Meter** (`core/src/meter.rs`). Bytes per file, hour and program, and the furthest position written to.
   `Meter::{wrote(program, bytes), write(program, path, bytes, end, hour), rename(from, to), drain(since)}`.
   Case of a path does not matter. At the limit, the files least rewritten go first.
2. **Rule and window** (`rules::is_rewriting(hours, now)`, `core/src/window.rs`). Per program: rewritten bytes per awake
   hour and per file pattern (numbers ignored).
3. **Store.** Tables `expected` (volume) and `odd` (alerted days, not history). Totals from older versions are dropped
   once: they counted network and pipes.
4. **Engine.** `tick(day, hour, activity, facts) -> usize` raises alerts itself; `Inspect`, the queue and the first-hour and
   weekly looks go. One alert per program, day and kind.
5. **Service.** `trace.rs`: one session for as long as the service runs, naming files every 15 s, checking for loss every
   minute and restarting on loss or a gap (standby). `sample_win.rs`: only process id to image path.
6. **Words.** Alert, Top writers, Status, README, PRIVACY, ROADMAP, test plan.
7. **Replay.** `core/examples/replay.rs` runs saved counter logs through the rule.
8. **Real PCs.** VM with Intel's program, then the laptop with standby and a download, then a desktop with a game.

## Review focus
- A file rewritten under ever-changing names; case differences; a large file written at its start only.
- "Expected" said after 6 hours, then a full 24: must not alert again at the same rate.
- Clock changes, midnight, standby of hours, a restart in the middle of the window.
- A process id reused between two programs; a program that has already ended.
- A build or index run writing 100,000 files.

## After review
Four reviewers read the branch. The largest change that came of it: no file lengths are looked up any more. Fixed too:
alerts without file names after a restart, repeats after midnight or a restart, "expected" for many or randomly named
files, a count that never expired, blame for another program's writes, reused process ids, and files closed long ago
kept in memory. What was left is in the roadmap's known issues.
