# Roadmap

Each phase ends when its "done when" is true.

## 1. v1 build (done)
Plan: `docs/superpowers/plans/`. Design: `docs/superpowers/specs/`.

## 2. Soak (now)
On one laptop, with the scenarios in `docs/test-plan.md`.
Done when: 24 hours including a midnight, a sleep and a reboot, every alert is explained, the
scenarios behaved as expected (or the gap is listed below), and the tray has been checked by eye.
It then stays installed; look again after a week, when the personal baseline starts to apply.

## 3. Exhaustive review
Standards and design, a security pass on everything that runs as SYSTEM, and the known issues below.
Done when: every finding is fixed or listed here with a reason.

## 4. Other PCs
Install on different hardware and compare what each records. Nothing uploads, so compare by
exporting from each PC.
One of them should be a developer's PC: compilers rewrite the same build files all day.
Done when: thresholds hold on a gaming desktop, a laptop and a developer's PC.

## 5. Tune
"Expected" re-alert factor (3x), false alarms from downloads and database-style rewriting,
sensitivity levels.

## 6. Go public
- [ ] Merge to `main` through a pull request (first run of the Windows CI job).
- [ ] Decide which email address the commit history shows; rewrite before publishing if needed.
- [ ] Repeat the secret and personal-detail scan over the whole history.
- [ ] Generate the update signing key on the owner's machine; keep it offline with a backup.
- [ ] Make the repository public; turn on private vulnerability reporting and branch protection.
- [ ] Turn on CodeQL (Rust and Actions) and secret scanning with push protection; require the CI
      checks on `main`.
- [ ] Test uninstall, and upgrade over an older version.

- [ ] Publish `docs/known-heavy-writers.md` with any confirmed entries; link it from the owner's profile.

## Alpha (next)
Brought forward from phases 6 and 7 so testers have a download page: public repository and a GitHub
pre-release, labelled alpha. Not signed for silent updates, and not announced in the app.
Done when: a tester outside the owner's network has installed it and a report from them arrived.

## 0.2.0
The number goes up with every release from here on; the four alphas before it all called themselves 0.1.0.
- [x] The tray icon shows the state: watching, an alert waiting (amber dot), or not watching (grey). A program on its way
  to an alert shows in the tooltip only.
- [x] Alerts explain known programs from `index/v3.json`: what the files are, whether the writing looks avoidable, what to
  change and what that costs. The alert still appears, and the app changes no settings itself.
- [x] After a silent install the tray starts, as winget needs.

## 0.3.0
- [x] Say how much it matters. Each alert, and each row in Top writers, estimates the share of a typical 1 TB drive's rated
  life the program would use in a year, and an alert says whether to worry. First guess at the levels: under 1% a year is
  fine, 1 to 10% is worth fixing, over 10% is urgent.

## 0.4.0
- [x] Alerts about volume say where the writing went.
- [x] New versions are announced, pre-releases included.
- [x] The tray survives an update the service installs by itself.
- [x] Update signing key in place, and one automatic update tested from start to finish.

## 0.5.1
- [x] Compared with the closest similar tools; the results are in the README. None caught the slow cases, stayed quiet on
  normal use and was as light, so WearWarden goes on.
- [x] Short bursts that come back on most days are reported.
- [x] One unusual day below 50 GB is not; a second within a week is.

## Next
1. To decide: a warning when all programs together write enough to matter, though none stands out.
2. A winget package.
3. "Share a summary", and a question after the first week.

## 7. Beta
A tagged release with the installer and its `.sig`, code-signed if SignPath accepts the project.
If not, Windows warns about an unknown publisher; the README says so.

## Before beta
- Error handling, debug mode and one-click bug reports:
  `docs/superpowers/specs/2026-12-25-error-reporting-design.md`.
- A winget package, so `winget install` works. It takes unsigned installers and checks their SHA-256;
  each version goes through Microsoft's review.
- Free code signing from [SignPath Foundation](https://signpath.org/terms). Left:
  a release built by the release workflow, two-factor login, and the application. Windows would show
  SignPath Foundation as the publisher.

- Watch every write and judge rewriting by itself (built; being tested on real PCs). Design:
  `docs/superpowers/specs/2026-12-27-watch-every-write-design.md`.

## Known issues
- If another trace session on the PC makes Windows drop nearly all events, WearWarden sees nothing and still says it is
  watching. Seen once, in a virtual machine where a measuring tool of this project was left running. Next: say so in Status.
- The pipe has no read timeout.
- A file name lookup that hangs costs one thread, three at most, until the service restarts.
- A rename that fails is taken to have worked, as the trace does not match results to requests.
- A program that replaces its own file just before its signature is checked is judged by the new file.
- The 20-times count is not saved, so a large file rewritten slowly on a PC restarted daily can be missed.
- A community list near 5 MB can exceed the 6 MB pipe message limit.
- A badly wrong system clock can erase all history.
- Other accounts' program names (not paths) appear in "Top writers".
- Access to the pipe by a second local user is untested.
