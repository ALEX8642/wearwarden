# Privacy

WearWarden has no accounts, ads or usage tracking. What it learns about your PC stays on your PC. It never reads what is inside your files.

## Kept on your PC

- How much each program wrote each day, for 90 days, and which of those days were unusual for it. How much it rewrote in each of the last 24 hours the PC was on. On which of the last 7 days it rewrote 5 GB or more. These hold no file names.
- Alerts you have not answered, with the paths of the files and folders they name. When you call an alert expected, the paths of its files or folders, without the numbers in them. These stay until you delete the history.
- Only administrators can read these. The app shows alerts and totals to the person who installed it. Programs that other people on the PC run are included, but paths inside their user folders are hidden.

To tell which files are written over and over, the service sees the path of every file any program opens. It keeps those in memory only. If it falls behind, Windows itself puts recent events, with such paths, in a temporary file that only administrators can read.
- Your settings and copies of any error reports, in %APPDATA%\WearWarden.

Uninstalling asks whether to delete the history. Delete %APPDATA%\WearWarden yourself if you want that gone too.

## Sent from your PC

Looking for updates and downloading the list of known programs. Once a day, from GitHub. It sends nothing about you or your PC beyond what any download does: your IP address and the name "wearwarden". You can turn this off during installation or later in the tray menu, under Settings.

Error reports. Automatic ones are off unless you say yes when the app asks. They hold an error code, where in WearWarden's code it happened, the app version, your Windows build and a count. "Report a problem" sends only when you press Send, and adds what you type, whether each part of the app is working, and its debug log if you turned that on. "See what's sent" shows all of it. The app adds no file paths or program names, so leave out anything private when you type.

Reports about an alert. Only when you choose "Send a report" and press Send, one program at a time. They hold the program's name, publisher and version, rounded figures for how much it writes, the WearWarden and Windows versions, why the alert was raised, and the names, sizes and amounts of the files and folders in the alert. They also hold what you type, and an email address or GitHub name if you want an answer. The name of your Windows user folder is replaced, but other names are not, so the window shows everything before you send it.

Both kinds go through a relay run by the maintainer on Cloudflare, which uses your IP address to limit floods and does not put it in the report. They are stored on GitHub in a private list only the maintainer reads.

Discussing an alert on GitHub. Only when you choose it, one program at a time. It holds the same details, as far as they fit in a link. The app shows everything first, then opens a GitHub page with the text filled in, where you can change it. GitHub gets the text when that page opens, but nobody else can see it until you submit it. What you submit is public and linked to your GitHub account.

## Others involved

- GitHub: https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement
- Cloudflare: https://www.cloudflare.com/privacypolicy/

Questions: https://github.com/ALEX8642/wearwarden/issues
