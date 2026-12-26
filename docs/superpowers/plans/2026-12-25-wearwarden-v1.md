# WearWarden v1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A quiet Windows app that warns when a program wastes SSD writes.

**Architecture:** A pure `core` crate holds every decision (rules, rewrite detection, scrubbing, index, storage). An elevated `service` crate samples and traces; an unelevated `tray` crate shows alerts and does all networking. They talk over a local named pipe.

**Tech Stack:** Rust; `ferrisetw` (tracing), `windows` and `windows-service` crates, `rusqlite` (bundled), `serde`/`serde_json`, `tray-icon`, `eframe`, `ureq` (tray only), Inno Setup. Check each library's current docs before using it.

**Spec:** `docs/superpowers/specs/2026-12-24-wearwarden-design.md`

## Global Constraints

- Windows 10/11. `core` also builds and tests on Linux.
- `service` has no networking code or networking dependency.
- Suspect rules: after 7 days of history, today > 5x typical and > 1 GB; or > 5x community busy day and > 1 GB; or > 50 GB. GB = 1,000,000,000 bytes.
- Inspection lasts at most 10 minutes. Rewriting = bytes written > 20x file size.
- Community data can raise an alert, never silence one.
- History kept 90 days. File contents are never read.
- The UI never calls traced writes physical SSD writes.
- **WearWarden itself writes under 10 MB a day** (plan's addition): history and logs stay in memory; save only on first install, shutdown, sleep, day change, an alert or a user action. No periodic saves. The index file is rewritten only when its content changed.

## Review Focus

1. Sleep, reboot or a reused process ID resets counters: no negative or giant deltas (Task 2).
2. An app updates into a new folder: its history carries over (Task 2).
3. Days the PC was off: left out of "typical", not counted as zero (Task 2).
4. A traced file is empty or deleted by the end: no divide-by-zero, still reported (Task 3).
5. The index download is broken or huge: the last good one stays (Task 5).

## Files

```
crates/core/src/{lib,sample,rules,rewrite,scrub,index,store,protocol}.rs
crates/service/src/{main,sample_win,signer,trace,engine,pipe}.rs
crates/tray/src/{main,alerts,share,download}.rs
spike/{rewriter,tracer}/     installer/wearwarden.iss     index/index.json     assets/icon.svg
```

---

### Task 1: Tracing test (go/no-go, throwaway)

Needs the owner's OK to install the Rust and MSVC build tools on the test PC and run an elevated program there.

**Files:** Create `spike/rewriter`, `spike/tracer`, `docs/spike-results.md`.

- [ ] **Step 1:** `rewriter <dir>`: every 2 s write a 20 MB `index.tmp` and rename it over `index.json`, 150 times (3 GB total).
- [ ] **Step 2:** `tracer <seconds>`: kernel file I/O trace (`FILE_IO_PROVIDER`, `FILE_IO_INIT_PROVIDER`); print per process and file: bytes written and renames.
- [ ] **Step 3:** Run both elevated for 5 minutes. Pass: rewriter's bytes within 5% of 3 GB; full path of `index.json` resolved; the rename seen; tracer under 5% of one core; no lost events.
- [ ] **Step 4:** Sample all processes' I/O counters once a minute for 10 minutes. Pass: under 0.5% of one core.
- [ ] **Step 5:** Record numbers in `docs/spike-results.md`, commit. **If any check fails, stop and revisit the design.**

### Task 2: Daily totals and suspect rules

**Files:** Create workspace `Cargo.toml`, `crates/core/src/{lib,sample,rules}.rs`.

**Produces:**
- `struct AppKey { publisher: Option<String>, program: String }` (program = lowercase exe file name; no path)
- `struct ProcSample { pid: u32, started: u64, app: AppKey, written: u64 }`
- `Accumulator::add(&mut self, samples: &[ProcSample]) -> HashMap<AppKey, u64>` (new bytes since last call)
- `struct Community { busy_day: u64 }`
- `enum Reason { AboveOwnNormal, AboveCommunity, DailyCap }`
- `fn judge(today: u64, history: &[u64], community: Option<&Community>, excluded: bool) -> Option<Reason>` (`history` holds only days the service ran; typical = median)

- [ ] **Step 1: Failing tests**

```rust
const GB: u64 = 1_000_000_000;
// sample.rs; p(pid, started, written) builds a ProcSample for one app
#[test] fn reused_pid_is_a_new_process() {
    let mut a = Accumulator::default();
    a.add(&[p(7, 100, 5 * GB)]);
    assert_eq!(a.add(&[p(7, 200, GB)])[&app()], GB);
}
#[test] fn counter_going_backwards_never_underflows() {
    let mut a = Accumulator::default();
    a.add(&[p(7, 100, 5 * GB)]);
    assert_eq!(a.add(&[p(7, 100, GB)]).get(&app()).copied().unwrap_or(0), 0);
}
#[test] fn processes_of_one_app_are_summed() {
    let mut a = Accumulator::default();
    assert_eq!(a.add(&[p(1, 1, GB), p(2, 2, GB)])[&app()], 2 * GB);
}
// rules.rs
#[test] fn own_normal_needs_seven_days() {
    assert_eq!(judge(2 * GB, &[GB / 10; 6], None, false), None);
    assert_eq!(judge(2 * GB, &[GB / 10; 7], None, false), Some(Reason::AboveOwnNormal));
}
#[test] fn small_writes_never_alert() { assert_eq!(judge(GB / 2, &[1; 30], None, false), None); }
#[test] fn daily_cap() { assert_eq!(judge(51 * GB, &[], None, false), Some(Reason::DailyCap)); }
#[test] fn community_cannot_silence() {
    let c = Community { busy_day: 100 * GB };
    assert_eq!(judge(2 * GB, &[GB / 10; 7], Some(&c), false), Some(Reason::AboveOwnNormal));
}
#[test] fn excluded_app_has_no_volume_alert() { assert_eq!(judge(80 * GB, &[], None, true), None); }
```

- [ ] **Step 2:** `cargo test -p wearwarden-core` fails to compile.
- [ ] **Step 3:** Implement. Accumulator tracks by `(pid, started)`; use saturating subtraction.
- [ ] **Step 4:** `cargo test -p wearwarden-core` passes. **Step 5:** Commit.

### Task 3: Rewrite detection

**Files:** Create `crates/core/src/rewrite.rs`.

**Produces:**
- `enum FileEvent { Write { path: String, bytes: u64, end_offset: u64 }, Rename { from: String, to: String } }`
- `struct Rewrite { path: String, written: u64, size: u64 }`
- `fn find_rewrites(events: &[FileEvent]) -> Vec<Rewrite>`: size = largest `end_offset` seen (minimum 1); a temp file's writes move to its rename target; report when written > 20 * size and written >= 100 MB (the floor is the plan's addition).

- [ ] **Step 1: Failing tests** (`MB = 1_000_000`; `w(path, bytes, end)`, `mv(from, to)` helpers)

```rust
#[test] fn temp_and_rename_counts_against_target() {
    let ev: Vec<_> = (0..30).flat_map(|_| [w("a.tmp", 20 * MB, 20 * MB), mv("a.tmp", "a.json")]).collect();
    assert_eq!(find_rewrites(&ev), vec![Rewrite { path: "a.json".into(), written: 600 * MB, size: 20 * MB }]);
}
#[test] fn large_sequential_download_is_fine() {
    let ev: Vec<_> = (1..=100).map(|i| w("game.pak", 10 * MB, i * 10 * MB)).collect();
    assert!(find_rewrites(&ev).is_empty());
}
#[test] fn zero_size_does_not_panic() { assert_eq!(find_rewrites(&[w("x", 200 * MB, 0)])[0].size, 1); }
```

- [ ] **Step 2:** Fails. **Step 3:** Implement. **Step 4:** Passes. **Step 5:** Commit.

### Task 4: Path scrubbing and share text

**Files:** Create `crates/core/src/scrub.rs`.

**Produces:**
- `struct Signature { program: String, publisher: String, version: String, typical_day: u64, busy_day: u64, locations: Vec<String>, rewrite_ratio: u32 }` (serde)
- `fn scrub_path(path: &str, known: &[(String, &'static str)], allowed: &[String]) -> String`
- `fn bucket(n: u64) -> u64`: round up to 1, 2 or 5 times a power of ten
- `fn share_text(app: &AppKey, sig: Signature) -> Option<String>`: `None` without a publisher; numbers bucketed

A segment survives only if it is a known-folder token or equals (ignoring case) an `allowed` word (publisher's first word, product name). The extension survives only if in `json db sqlite log tmp dat bin xml etl cache`. Everything else is `*`. `busy_day` = 95th percentile day.

- [ ] **Step 1: Failing tests**

```rust
#[test] fn keeps_only_allowed_parts() {
    let known = vec![(r"C:\Users\jsmith\AppData\Local".to_string(), "%LOCALAPPDATA%")];
    let got = scrub_path(r"C:\Users\jsmith\AppData\Local\Acme\Secret Project\jsmith-notes.json", &known, &["Acme".into()]);
    assert_eq!(got, r"%LOCALAPPDATA%\Acme\*\*.json");
}
#[test] fn unknown_root_and_extension_reveal_nothing() {
    assert_eq!(scrub_path(r"\\nas\jsmith\taxes.pdf", &[], &[]), r"*\*");
}
#[test] fn unsigned_app_cannot_be_shared() { assert!(share_text(&unsigned_app(), sample_sig()).is_none()); }
#[test] fn buckets() { assert_eq!((bucket(31), bucket(100), bucket(101)), (50, 100, 200)); }
```

- [ ] **Step 2:** Fails. **Step 3:** Implement; unmatched leading folders collapse to one `*`. **Step 4:** Passes. **Step 5:** Commit.

### Task 5: Community index and exclusions

**Files:** Create `crates/core/src/index.rs`, `index/index.json`.

**Produces:**
- `struct Index { entries: Vec<Signature> }`
- `fn parse_index(bytes: &[u8]) -> Result<Index, IndexError>`: reject over 5 MB, unknown fields, strings over 200 characters
- `Index::community(&self, app: &AppKey) -> Option<Community>`: match publisher and program
- `struct Exclusions(Vec<AppKey>)`, `Exclusions::contains(&self, &AppKey) -> bool`: publisher and program must both match; unsigned never matches

- [ ] **Step 1: Failing tests:** `rejects_oversize` (`parse_index(&vec![b' '; 5_000_001]).is_err()`), `rejects_unknown_field`, `rejects_truncated`, `name_alone_is_not_excluded` (`!ex.contains(&AppKey { publisher: None, program: "steam.exe".into() })`), `other_publisher_is_not_matched`.
- [ ] **Step 2:** Fail. **Step 3:** Implement. **Step 4:** Pass. **Step 5:** Commit.

### Task 6: Local store

**Files:** Create `crates/core/src/store.rs`.

**Produces:** `Store::open(path)`, `add_day(&AppKey, day: u32, bytes: u64)`, `history(&AppKey, before: u32) -> Vec<u64>`, `mark_running(day: u32)`, `prune(today: u32)`, `delete_all()`, plus alert state `set_expected(&AppKey)`, `snooze(&AppKey, until_day: u32)`, `is_muted(&AppKey, day: u32) -> bool`. Day = days since 1970, local time.

- [ ] **Step 1: Failing tests:** `off_days_are_absent_not_zero` (run days 1 and 3, app wrote only on 1: `history` = `[bytes, 0]`, day 2 absent), `prune_drops_older_than_90_days`, `delete_all_empties`, `history_ignores_install_folder` (same `AppKey` after an update returns earlier days), `snooze_expires`.
- [ ] **Step 2:** Fail. **Step 3:** Implement with `rusqlite`. **Step 4:** Pass. **Step 5:** Commit.

### Task 7: Windows sampling and publisher identity

**Files:** Create `crates/service/src/{sample_win,signer}.rs`.

**Produces:** `fn sample() -> Vec<ProcSample>` (`GetProcessIoCounters`; skip processes that cannot be opened); `fn publisher(exe: &Path) -> Option<String>` (`WinVerifyTrust`; `Some` only for a valid signature; cached by path and modified time); `fn default_exclusions() -> Exclusions`.

- [ ] **Step 1:** Windows tests: `notepad.exe` has a publisher; a copy with one byte appended or changed inside the signed region has none; own process appears in `sample()`.
- [ ] **Step 2:** Fail. **Step 3:** Implement. **Step 4:** Pass.
- [ ] **Step 5:** Read the real signer names from installed Steam, Epic, GOG Galaxy, Ubisoft Connect and EA app binaries and put those exact strings in `default_exclusions()`. Never guess one; list any launcher not available to read. Commit.

### Task 8: Inspection tracing

**Files:** Create `crates/service/src/trace.rs`.

**Consumes:** `FileEvent`. **Produces:** `fn inspect(pids: &[u32], limit: Duration) -> Result<Vec<FileEvent>, TraceError>`; one trace at a time, `limit` capped at 600 s, events for other processes dropped on arrival, writes aggregated per file so memory stays bounded.

Follow `docs/spike-results.md`: duplicate and paging filters, large buffers, and close the open-file name gap (test: a file held open since before the trace is named).

- [ ] **Step 1:** Elevated test using the spike rewriter: `find_rewrites(&inspect(..)?)` reports `index.json`.
- [ ] **Step 2:** Fails. **Step 3:** Implement from the spike's findings. **Step 4:** Passes. **Step 5:** Commit.

### Task 9: Service engine and pipe

**Files:** Create `crates/service/src/{main,engine,pipe}.rs`, `crates/core/src/protocol.rs`.

**Produces:**
- `struct Alert { id: u64, app: AppKey, today: u64, typical: Option<u64>, reason: Option<Reason>, rewrites: Vec<Rewrite> }`
- `enum Request { GetAlerts, Expected(u64), Snooze(u64), ShareText(u64), DeleteHistory, SetIndex(Vec<u8>) }`
- `enum Response { Alerts(Vec<Alert>), Text(Option<String>), Ok, Error(String) }`

Saving: the engine holds today's totals and a capped in-memory log, and calls the store only on the events in Global Constraints (handle the service's shutdown and power notifications). The log is written out with an error or alert, never line by line.

Engine, each minute: sample, accumulate, `judge`, skip muted, inspect suspects (once per app per day). First run: after one hour, inspect the 5 heaviest writers. Excluded apps: inspect once a week if they are among the 5 heaviest, and alert only on rewrites. The drive's total-writes counter (NVMe/SMART) is read daily and sent with alerts; omit it where unreadable.

Pipe: only the installing user and admins; messages capped at 6 MB. `SetIndex` goes through `parse_index`, and a failure keeps the previous index.

- [ ] **Step 1: Failing tests** against `engine` with fake sampler and tracer: `first_run_inspects_heaviest`, `suspect_inspected_once_per_day`, `excluded_app_alerts_only_on_rewrites`, `bad_index_keeps_previous`, `muted_app_is_silent`, `quiet_day_saves_nothing_between_events` (1,000 ticks within one day, no alert: the fake store sees no write), `shutdown_sleep_day_change_and_alert_each_save`; plus `cargo tree -p wearwarden-service` lists no `ureq`, `reqwest` or `hyper`.
- [ ] **Step 2:** Fail. **Step 3:** Implement. **Step 4:** Pass; check another local user cannot open the pipe. **Step 5:** Commit.

### Task 10: Tray app

**Files:** Create `crates/tray/src/{main,alerts,share,download}.rs`.

**Consumes:** `Request`/`Response`. Runs unelevated.

Alert shows app, amount, normal, files, with Details / Expected / Snooze (7 days). Share shows the exact text, then states: "Submitting on GitHub is public and linked to your account." It opens a prefilled issue only after confirmation. Index download is a daily fetch of one file, with a setting to turn it off.

- [ ] **Step 1: Failing tests:** `alert_text_is_one_sentence`, `alert_never_says_ssd_writes_for_traced_bytes`, `share_url_contains_only_shown_text`, `download_off_makes_no_request`.
- [ ] **Step 2:** Fail. **Step 3:** Implement. **Step 4:** Pass; run the rewriter end to end and see the alert. **Step 5:** Commit.

### Task 11: Installer and soak

**Files:** Create `installer/wearwarden.iss`, `README.md`.

- [ ] **Step 1:** Installer registers the service, restricts the data folder to admins and the installing user, adds the tray to startup, and offers data removal on uninstall.
- [ ] **Step 2:** Run 48 hours on the test PC. Pass: under 1% of one core on average, under 100 MB memory, under 10 MB written per day, no false alert left unexplained.
- [ ] **Step 3:** README states what is collected, what sharing reveals, and the limits. Commit.

### Task 12: Repo basics (do before Task 2)

**Files:** `LICENSE` (MIT), `index/LICENSE` (CC0), `README.md`, `.github/workflows/ci.yml`, `rustfmt.toml`, `deny.toml`.

- [ ] CI on every push: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test -p wearwarden-core`, dependency audit (`cargo deny check`), all on Linux. Windows build and tests only on pull requests and `main`.
- [ ] Run the same commands locally before committing.

### Task 13: Sensitivity, "Expected" re-alert, top-writers window, icon

**Files:** `crates/core/src/{rules,store}.rs`, `crates/tray/src/top.rs`, `assets/icon.svg`.

**Produces:** `enum Sensitivity { Quiet, Normal, Sensitive }` with (multiple, floor): (10, 5 GB), (5, 1 GB), (3, 500 MB), passed to `judge`; `set_expected(&AppKey, accepted: u64)`; muted while today < 3 * accepted; `Store::top(since: u32, n: usize) -> Vec<(AppKey, u64)>`.

- [ ] Tests first: `quiet_needs_more_than_normal`, `expected_realerts_at_three_times`, `new_rewriting_realerts_despite_expected`, `top_orders_by_total`.
- [ ] Icon: drive with heartbeat line; render at 16, 32, 256 px and have the owner pick.

### Task 14: Updates

**Files:** `crates/core/src/update.rs`, `crates/tray/src/download.rs`, `crates/service/src/update.rs`.

**Produces:** `fn verify_update(package: &[u8], signature: &[u8], public_key: &[u8], new: Version, installed: Version) -> Result<(), UpdateError>` (ed25519 over version and package).

- [ ] Tests first: `rejects_wrong_key`, `rejects_tampered_package`, `rejects_downgrade`, `rejects_relabelled_version`, `silent_install_off_by_default`.
- [ ] Service copies the package to an admin-only folder, verifies that copy, then runs it. Enabling silent install needs an elevated prompt.
- [ ] Signing is a local script run by the owner; the private key never enters the repo or CI.

**Before any public release (owner's decision):** making the GitHub repo public.
