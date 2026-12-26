# Controlled tests

Run on the test laptop. For each, note the time, then compare **Top writers** and **Alerts**.

Keep in mind: until a program has 7 days of history, volume alone alerts only above 50 GB, and
rewriting is looked for only when a program is traced: the five heaviest about an hour after a
first start, and after that only programs that trip a volume rule.

| Scenario | Who | Expected | Checks |
|---|---|---|---|
| `tools/rewriter` running during the first-hour trace | script | alert: rewriting | the basic catch |
| `tools/rewriter` started after it | script | no alert (known gap) | how big the gap is |
| Game update in Steam or Epic | you | listed, no alert | excluded launchers |
| Windows Update install | you | listed, no alert | system servicing |
| App updates (winget or UniGetUI) | you or script | no alert | bursts from installers |
| Search index rebuild | you | listed; note any alert | database-style rewriting |
| Large file download or copy (10 GB) | script | listed, no alert | network and copy noise |
| Sleep, wake, reboot | you | service and tray return, no errors | recovery |

Test writes become part of the recorded history. Use **Delete history** afterwards if the baseline
should be clean.
