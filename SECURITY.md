# Security

WearWarden's service runs as SYSTEM, so security reports matter.

Please report a vulnerability privately with GitHub's "Report a vulnerability" button on the
Security tab, not in a public issue. Include the version, your Windows build and how to reproduce it.

Only the latest release is supported.

What it relies on: the service has no networking code; its data folder is limited to
administrators and SYSTEM; the tray talks to it over a local pipe limited to the installing user;
updates must be signed with the project's key.
