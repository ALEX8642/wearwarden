# Changelog

## 0.6.1 (alpha)
- After an update, WearWarden no longer shows and reports errors of the version before it as its own.
- A report about an alert names the program's version even if the PC was restarted in between.
- A problem report says why the service is not running, if Windows knows.
- If Windows drops most of what programs write for several minutes, the tray icon and Status say that WearWarden is not
  watching. Before, they said that all was well.

## 0.6.0 (alpha)
- If a program on the [list of known heavy writers](docs/known-heavy-writers.md) runs on your PC, WearWarden tells you
  once: what it does and what you can do. Once a version that solves the problem is listed, it tells you to update,
  unless you already have. The check happens on your PC.
- An alert can be reported without a GitHub account: "Send a report" goes to a private list only the maintainer reads. You
  see all of it first, and can add what you were doing and how to reach you.

## 0.5.2 (alpha)
- Reporting an alert on GitHub also snoozes it for a week, so it needs no second answer.
- The report starts with two questions for you to answer, and its title names the program.
- "This is expected" says when you will hear about the program again.

## 0.5.1 (alpha)
There was no 0.5.0.
- Sharing an alert includes the names of the files and folders, why it was raised, and the WearWarden and Windows
  versions, because without them nobody could tell what a program was writing. You see all of it first and can change it
  on GitHub before you submit.
- The first start says that WearWarden is running and where to find it. Starting it again says so too, instead of adding
  a second icon.
- New: a program that rewrites the same files in short bursts, at least 5 GB a day on 5 of the last 7 days, gets an
  alert. WearWarden cannot tell whether that is waste or work the program has to do, and the alert says so.
- "Writes far more than usual" waits for a second such day within a week, so one large job stays quiet. More than 50 GB in
  a day is still reported at once.
- Deleting the history removes everything except your settings.

## 0.4.0 (alpha)
- Alerts about how much a program wrote list the folders most of it went to, and the file that stands out in each.
- The app says when a new version is out, and the tray menu links to it. Earlier versions looked for full releases only,
  and there were none.
- If you let updates install by themselves, the tray comes back as the new version.
- When the history cannot be read or saved, the error report includes SQLite's error number, so the cause can be found.

## 0.3.0 (alpha)
- Alerts say whether your SSD is at risk: about how much of a typical 1 TB drive's rated life the writing would use in a
  year. Waste that is no danger to the drive is still reported, and says so.
- Top writers shows the same estimate for each program.

## 0.2.0 (alpha)
- The tray icon shows the state: an amber dot while an alert waits, grey when nothing is being watched. Pointing at it
  says more, such as which program is closest to an alert.
- Alerts explain programs we have measured: what the files are for, whether the writing looks avoidable, what you can
  change and what that costs. First: Intel's Computing Improvement Program and Firefox.
- The tray starts after a silent install.
- Installing over a running WearWarden without a wizard works, and a failed install starts the service again.
- Every release now has its own version number. Alphas 1 to 4 all called themselves 0.1.0.

## 0.1.0 (alphas 1 to 4)
- Watches every file write instead of taking short looks, so slow, steady rewriting is caught within a day of
  use. Network traffic no longer counts, so totals are lower than before.
- Rewriting never becomes normal by going on for long. "This is expected" covers those files at that rate.
- Updating from an earlier alpha starts the totals again and drops open alerts and "expected" answers, as they
  counted something else. Snoozes and settings stay.
- Per-program write totals with alerts for unusual volume and repeated rewriting.
- About window with the exact build, and a heartbeat.
- One look for every window, alert buttons that explain themselves, top writers as bars, and a
  tidier tray menu.
- Tray app: alerts, top writers, sensitivity, excluded programs, community list, signed updates.
- Error handling, a status window, debug logging and one-click bug reports.
- Privacy policy shown by the installer, which can also turn off the daily download.
- Releases built by GitHub, with proof of where they came from.
- Installer with a data folder limited to administrators and SYSTEM.
- The Start menu entry is optional.
- The installer no longer runs PowerShell, and uninstalling waits for the service so nothing is left behind.
- "Ignore how much it writes" no longer hides rewriting for a week, and an alert stays open if your answer
  cannot be saved.
- A trace uses limited memory and cannot follow a reused process id to the wrong program.
- Setup stops if the running service cannot be stopped, and works with a disconnected remote session.
- Runs on a clean Windows, without the Visual C++ runtime installed.
- Unanswered alerts and your choices survive a restart; a trace that ends after midnight still alerts.
- The tray talks only to a pipe made by an administrator or SYSTEM.
