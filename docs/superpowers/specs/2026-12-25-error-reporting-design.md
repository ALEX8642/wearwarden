# Errors, debugging and bug reports: design

## Intent
The app will run on PCs the maintainer cannot see. Every failure must be noticed, recorded and easy
to send, and reports should lead to fixes with as little manual work as possible.

## Goals
- No failure is silent.
- Sending a report takes one click: no account, no file to attach.
- Reports are triaged automatically and fixes arrive as draft pull requests.

## Non-goals and anti-goals
- No usage analytics, install ID, memory dumps, file contents, paths or program names.
- Nothing is sent without consent. The service still has no networking code.
- Logging must not itself wear the SSD.
- Nothing is merged, released or signed automatically.

## Errors
- Every failure has a stable code. A log entry holds the code, the place in our source, the Windows
  error number, a count and first and last times.
- The service and tray each keep a log capped at 1 MB plus one old copy. Repeats are counted in
  memory and written at most hourly and at stop. A new kind of error is written at once.
- Panics are recorded. A worker that dies (pipe, trace, download) is restarted; three failures in
  an hour mark it "not working".
- An unclean stop is detected at the next start and recorded.
- History that cannot be read is an error, not an empty history: no judging until it reads again.
- A new pipe request returns status and recent errors. If the service is unreachable, the tray
  records its Windows service state and exit code.

## Debug mode and status
- A tray toggle for detailed local logging. It turns itself off after 24 hours.
- A Status window: version, each part working or not, last error.

## Reports
Sent by the tray to a relay over HTTPS.

**Automatic** (off by default; asked at install; tray toggle). Fixed fields only: app version,
Windows build, part, error code, source location, error number, count. At most one per error per
version per week.

**Report a problem** (tray menu, and a button on error messages). A small window: an optional
"What went wrong?" box, one **Send report** button, and a "See what's sent" link. It adds status
and recent errors to the fixed fields, and the debug log if debug mode is on, scrubbed of
usernames and paths. If sending fails, it retries later and offers to save the file.

Every report sent is kept in `%APPDATA%\WearWarden\reports`.

## Relay
A Cloudflare Worker on its `workers.dev` address.
- Accepts only the two shapes above, size-limited. Unknown fields or codes are rejected.
- Holds a token that can only write issues in the private repo `wearwarden-reports`.
- One issue per app version, error code and location, so a bug that returns is new; repeats raise a count.
- Limits requests per address and new issues per day.

## Triage and fixing
- Anyone can post to the relay, so every report is untrusted input.
- Automatic reports: triaged and, when the cause is in our code, given a draft pull request.
- Manual reports contain free text: no AI runs on them until the owner adds a label. The relay's
  token makes the owner the issue author, so the workflow must check the label, not the author.
- Draft fixes pass the same tests and security scans as any change, and must be opened in a way
  that triggers them. The agent cannot edit workflow files.
- The agent cannot merge or release. `main` requires the owner's review. The signing key is never in CI.

## Approaches
- **Relay (chosen):** one click, no account. Costs a small service to maintain.
- **Prefilled GitHub issue:** no server, but needs an account and several steps.
- **Save a file:** simplest, and most people would not send it.

## Order of work
1. Errors, logs, status, debug mode.
2. Relay and both report paths.
3. Triage and fix workflow.
Then reinstall and restart the 48-hour soak.

## Owner steps
Create `wearwarden-reports` and its token, deploy the Worker, add the Claude token to CI.

## Left to the builder
Code names, log format, the window toolkit, the Worker's storage for counts.
