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

## 7. Beta
A tagged release with the installer and its `.sig`, code-signed if SignPath accepts the project.
If not, Windows warns about an unknown publisher; the README says so.

## Before beta
- Error handling, debug mode and one-click bug reports:
  `docs/superpowers/specs/2026-12-25-error-reporting-design.md`.
- A release workflow that builds the installer on GitHub; signing updates stays manual.
- Free code signing from [SignPath Foundation](https://signpath.org/terms). Needs: a published release,
  the workflow above, a privacy policy shown by the installer, a "Code signing policy" section in the
  README, name and version details on every program, and two-factor login. Windows would show
  SignPath Foundation as the publisher.

- Watch every write (cheaply), and judge waste rather than volume; the README's "What it misses
  today" is the reason.

## Known issues
- The pipe has no read timeout.
- A queued trace can hold a reused process ID.
- A file name lookup that hangs costs one thread until the service restarts.
- The tray stays closed after a silent update.
- A community list near 5 MB can exceed the 6 MB pipe message limit.
- A badly wrong system clock can erase all history.
- Excluded launchers are inspected again after each reboot.
- Other accounts' program names (not paths) appear in "Top writers".
- Access to the pipe by a second local user is untested.
