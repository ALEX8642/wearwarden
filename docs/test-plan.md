# Controlled tests

Run on the test laptop. For each, note the time, then compare **Top writers** and **Alerts**.

Keep in mind: until a program has 7 days of history, volume alone alerts only above 50 GB, and
rewriting takes 2 GB spread over 6 different hours.

| Scenario | Who | Expected | Checks |
|---|---|---|---|
| `rewriter <dir> 210 120` (7 hours) | script | one alert, with its file | the basic catch |
| `rewriter <dir>` (5 minutes) | script | no alert | bursts |
| Game update in Steam or Epic | you | listed, no alert | excluded launchers |
| Windows Update install | you | listed, no alert | system servicing |
| App updates (winget or UniGetUI) | you or script | no alert | bursts from installers |
| Search index rebuild | you | listed; note any alert | database-style rewriting |
| Large file download or copy (10 GB) | script | listed, no alert | network and copy noise |
| Hours of standby, wake, reboot | you | service and tray return, no errors, no large trace backlog | recovery |

Test writes become part of the recorded history. Use **Delete history** afterwards if the baseline
should be clean.
