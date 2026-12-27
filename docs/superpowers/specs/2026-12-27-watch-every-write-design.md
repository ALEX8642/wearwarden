# Watch every write: design

Status: waiting for approval. Replaces the 10-minute trace in `2026-12-24-wearwarden-design.md`.

## Why
The first version totals each program's writes and traces it for 10 minutes only when the total looks odd.
On a laptop, Intel's Computing Improvement Program rewrote its databases by at least 10 GB in 24 hours and was
never flagged: about 88 MB per 10 minutes, under the trace's 100 MB. The totals mislead too. They include
network and pipes: one chat app showed 12 GB in total, against 168 MB written to files in a day.

## What we measured
The test counter (`tools/churn`) watched every write. "Rewritten" is bytes written beyond the file's size, for files
written more than 20 times over.

| Log | Hours | Most rewritten | Next |
|---|---|---|---|
| Laptop | 24 | Intel esrv_svc 10.6 GB, in 20 separate hours | Windows Search 0.6 GB |
| Desktop, game and downloads | 4.7 | a game's shader cache 3.4 GB, mostly in 2 hours | Windows Search 3.0 GB, in 4 hours |
| Desktop, ordinary day | 13.2 | svchost 0.14 GB | CompatTelRunner 0.10 GB |

Replaying these logs, "2 GB over at least 4 hours" catches Intel but also flags Windows Search. "2 GB over at least
**6** hours" flags only Intel, after 6 hours. Three logs from two PCs is little data, so the limits are a first
guess, kept in one place.

Cost: 0.22% of one core. Memory was 19 MB but peaked at 111 MB, and 738,936 events were lost. Windows logged why: the
trace's backlog file filled up as the laptop woke from almost 4 hours of standby. The counter had not run in that
time while Windows went on queuing events.

## Goals
- Catch steady, pointless rewriting within a day of use, whatever its speed.
- Under 1% of one core and under 50 MB at peak, including after standby.
- No trace backlog written to the user's disk in normal use.

## Not goals
- Flagging big one-off writes such as downloads, updates and installs.
- Writes made only through memory mapping (still not seen; stays in the README's limits).
- Uploading anything new.

## Approaches
1. **One trace, always on (chosen).** Sees every write, so nothing depends on guessing when to look.
2. Lower the 100 MB limit of the 10-minute trace. Smallest change, but it still only looks when a total is odd,
   and steady rewriting becomes a program's normal total.
3. Short traces at random times. Cheaper, but the cost is already low, and it can only estimate.

## How it works
**Counting.** The service keeps one trace open and adds up, per program, bytes written to files and bytes rewritten.
Only files on a drive letter count. A file deleted or replaced by a rename keeps counting towards its
program, so writing a new temporary file each time does not hide rewriting. Memory limits are fixed: files being
rewritten are kept in preference to the rest, and what is dropped still counts in its program's total.

**Rewriting rule.** Over the last 24 hours the PC was awake, a program rewrote at least 2 GB, with at least 50 MB in
each of 6 different hours. Awake hours, so that a PC used for a few hours each evening is covered too.
The rule never learns: rewriting does not become normal by going on for long.

**Volume rule.** Stays as it is, but uses bytes written to files instead of all I/O. Days that raised an alert the user
did not call expected no longer count towards what is normal.

**"Expected".** For rewriting, it covers the files in the alert at the rate they had. Numbers in names are ignored,
as Intel's moved from `w-000011.db` to `w-000012.db`. Other files, or three times the rate, alert again. For volume, it
covers the whole day's total rather than the part seen when the user answered.

**Lost events and standby.** The service checks for lost events every minute. After a loss it restarts the trace and
finds the names of open files again. Figures are then shown as "at least". Losing events can only make a program look
better, never worse. The trace is paused in standby if Windows tells the service in time; otherwise a small cap on
the backlog keeps it off the disk.

**Saving.** Per program and hour, only totals, at the moments already used for saving. File paths are saved only in
alerts, as now, and for files the user called expected. PRIVACY.md gets that last point.

## What goes away
The trace queue, its process id checks, the weekly look at excluded programs and the first-hour look at the
heaviest writers. Top writers switches to real file writes, so its numbers will drop.

## Steps
1. Put the counting and the rule in `crates/core` with tests, and a tool that replays saved logs against it.
2. Move the service to the always-on trace: memory limits, lost events, standby.
3. "Expected", Top writers and alert texts.
4. Run on the laptop for 24 hours with several standbys and a large download, then a desktop with a game.

Done when a rewriter as slow as Intel's is flagged within a day, nothing else on either PC is, and the goals above hold.

## Open
- Compilers: a tester's build logs should show whether 2 GB over 6 hours is too eager.
- The 20x cut-off hides a large file rewritten 15 times. Lowering it needs new logs, as the saved ones lack those files.
- Windows Search after many files change is the closest false alarm. If it passes 6 hours, it gets its own wording
  rather than an exemption.
