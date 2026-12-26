# Error handling and bug reports Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans. TDD for every `core` and relay change.

**Goal:** no failure is silent, and a user can report one in a click.
**Architecture:** all logic in `core` (`diag`, `report`); service records, tray shows and sends; a Worker turns reports into issues.
**Spec:** `docs/superpowers/specs/2026-12-25-error-reporting-design.md`

## Global Constraints
- The service gets no networking code.
- Reports and the debug log hold no paths, program names or usernames. The only free text is the user's own description.
- Error files are written at once for a new kind of error, otherwise at most hourly and at stop.
- Relay body limit 16 KB, description 2000 characters.
- Automatic reports off until the user says yes; one per error per version per 7 days.

## Review Focus
- A panic inside a dependency carries a path under the builder's user folder: it must report `dependency`.
- The error file cannot be written (disk full, a folder in its place): the app carries on and does not loop.
- A damaged error file: start empty, never crash at start.
- Junk, oversized or extra-field bodies at the relay: rejected before any GitHub call.
- A backwards clock: reports are not sent in a flood.

## Tasks

### 1. `core::diag`
`Code` (enum, `as_str`), `Entry {code, location, os_error: Option<i32>, count, first, last}` (seconds),
`Errors::open(path) -> Errors`, `record(code, location, os_error, now)`, `flush_due(now)`, `flush()`, `entries()`;
`DebugLog::new(path)`, `line(event: &'static str, n: u64, now)` rotating at 1 MB to `.old`, `tail(max) -> String`;
`Restarts::failed(now) -> bool` (false on the third failure inside an hour); `location(file, line) -> String`.
Tests: repeats count, not append; new kind written at once, repeat not before an hour; 200-entry cap;
damaged and unwritable file; rotation; third failure in an hour; dependency path reduced.

### 2. `core::report`
`Fixed {version, windows_build, part, code, location, os_error, count}`, `Report::Auto(Fixed)`,
`Report::Manual {version, windows_build, description, parts, errors, debug_log}` serialised with `kind`.
`manual(..)` truncates to the limits; `due(sent: &[(String, u64)], &Fixed, now) -> bool`.
Tests: serialised keys exactly; truncation on a char boundary keeps under 16 KB; weekly rule; backwards clock.

### 3. Protocol and engine
`Request::{GetStatus, SetDebug(bool)}`, `Response::Status(Status {version, parts: Vec<(String, bool)>, errors: Vec<Entry>, debug_log: Option<String>})`.
`Engine::take_fault() -> Option<Code>`. A history that cannot be read means no alert and a fault, not an empty history.
Tests: broken table raises a fault and no alert; failed save raises a fault.

### 4. Service
Error and debug files in the data folder; panic hook; `supervise(part, work)` around pipe and trace threads;
`running` marker for unclean stop; every `eprintln` becomes a recorded code; debug mode ends after 24 h.
Tests (Windows): a panicking worker is restarted then marked not working; status over the pipe.

### 5. Tray: errors, status, debug
Tray error file in `%APPDATA%\WearWarden`; failed downloads, saves and service calls recorded; panic hook.
Menu: Status window, Debug logging (24 h), Send error reports automatically, Report a problem.
First run asks about automatic reports, default No.

### 6. Tray: sending
`send.rs`: POST to `option_env!("WEARWARDEN_REPORT_URL")`; queue in `reports\pending`, keep sent copies in `reports\sent`,
retry every 10 minutes, offer the file if sending fails. A small window: optional text, Send report, See what's sent.

### 7. Relay (`relay/`, plain JavaScript, no dependencies)
`handle(request, env, fetch)`: POST only; strict shape and codes; `[auto] CODE at location` issue found or created,
repeats raise a count; manual issues labelled `manual`; at most 20 new issues a day; per-address limit.
Tests with `node --test` and a fake GitHub.

### 8. Triage workflow (`.github/workflows/triage.yml`)
Scheduled. Reads the reports repo; automatic reports always, manual ones only with the `triage` label.
Read-only agent writes a patch; a separate step opens a draft PR; workflow files may not change.
Cannot be run until the repo, secrets and `main` merge exist.

### 9. On the test laptop
Build with the URL of a stand-in relay on the local network; install; force a tray error; send both report kinds;
restart the 48-hour soak.
