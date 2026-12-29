# Runbook: measure Intel's Computing Improvement Program

How to repeat the measurement in [known heavy writers](known-heavy-writers.md). Part 1 takes an hour on a PC that already
has the program. Part 2 is the full test on a clean Windows virtual machine. Results that disagree with ours are
just as useful.

## Part 1: quick check, nothing to install

1. Open PowerShell as administrator and paste:

   ```powershell
   $dir = 'C:\Windows\System32\config\systemprofile\AppData\Local\Intel\SUR\QUEENCREEK\intermediate_data'
   Get-CimInstance Win32_Process -Filter "Name='esrv_svc.exe'" |
     Format-List CreationDate, WriteTransferCount, WriteOperationCount
   Get-ChildItem $dir -Filter *.db | Format-Table Name, Length
   ```

2. Wait an hour with the PC on, then run it again.
3. Compare. `WriteTransferCount` is every byte the service has written since `CreationDate`. If it grows by far more than
   the files do, the files are being rewritten.

`WriteTransferCount`, like Task Manager's "I/O write bytes", also counts writes that are not to files, such as to devices or
the network. To confirm, open Resource Monitor, Disk tab: it lists the files being written. The full test below counts
writes to files only.

In our virtual machine, five minutes added 2.9 MB of writes while the file grew by 0.05 MB.

No output from the first command means the service is not running or not installed.

## Part 2: full test in a virtual machine

You need a Windows 11 virtual machine you can throw away, 24 hours, and Rust with the Visual Studio C++ build tools
on some Windows PC to build the counter.

1. **Build the counter.** In a copy of this repository:

   ```powershell
   cd tools\churn
   cargo build --release --locked
   ```

   Copy `target\release\churn.exe` to `C:\lab` in the virtual machine.
2. **Get the program** from
   [Intel's download page](https://www.intel.com/content/www/us/en/download/19652/intel-computing-improvement-program.html).
   We tested 2.4.11261. Check that the file is signed: `Get-AuthenticodeSignature <file>` should say `Valid` and name
   Intel Corporation.
3. **Turn off sleep:** `powercfg /change standby-timeout-ac 0`
4. **Take a snapshot** of the virtual machine.
5. **Disconnect its network** in the virtual machine's settings. The program collects usage data and asks you to agree to
   that; this way none of it leaves the machine. It also means the test does not cover what happens after an upload.
6. **Start the counter** in an administrator PowerShell and leave the window open:

   ```powershell
   C:\lab\churn.exe C:\lab\churn.log 24
   ```

7. **Install the program** and accept its terms.
8. **Leave it for 24 hours.** The counter adds a report to the log every ten minutes.
9. **Read the last report.** Its first line should say `lost 0` and `buffers-lost 0`; otherwise the figures are
   minimums. Then find `esrv_svc.exe`. For each file, `written` divided by `size` is how many times over it was written.
   Sizes per file are in bytes, and the per-program totals are in MiB.
10. **Cross-check** with the commands in part 1. Both counts should be close.

### Look inside the database

Only the system account may read the file, and the service keeps it open. So run the copy as the system account, once, from
an administrator PowerShell:

```powershell
@'
$dir = 'C:\Windows\System32\config\systemprofile\AppData\Local\Intel\SUR\QUEENCREEK\intermediate_data'
$from = [IO.File]::Open("$dir\w-000000.db", 'Open', 'Read', 'ReadWrite,Delete')
$to = [IO.File]::Create('C:\lab\copy.db')
$from.CopyTo($to); $to.Close(); $from.Close()
'@ | Set-Content C:\lab\copy.ps1
$run = New-ScheduledTaskAction -Execute powershell.exe -Argument '-NoProfile -ExecutionPolicy Bypass -File C:\lab\copy.ps1'
Register-ScheduledTask -TaskName copy-db -Action $run -User SYSTEM | Out-Null
Start-ScheduledTask copy-db
Start-Sleep 10
Unregister-ScheduledTask copy-db -Confirm:$false
```

Open the copy with any SQLite tool. A copy taken during a write can be damaged, so run `PRAGMA integrity_check;` first and
copy again if it does not say `ok`. Then count the rows:

```sql
SELECT (SELECT COUNT(*) FROM COUNTERS_DOUBLE_TIME_DATA)
     + (SELECT COUNT(*) FROM COUNTERS_STRING_TIME_DATA)
     + (SELECT COUNT(*) FROM COUNTERS_ULL_TIME_DATA)
     + (SELECT COUNT(*) FROM COUNTERS_LL_TIME_DATA);
```

**Do not post the database.** It holds the full command line of every program that started, which can include file names or
even passwords, and your Windows account ID.

### See how much of the writing is avoidable

On Linux or WSL, [`tools/intel-cip-replay.py`](../tools/intel-cip-replay.py) saves the same rows again in batches of
different sizes and counts the bytes written:

```sh
python3 tools/intel-cip-replay.py copy.db
```

| Same 645,535 rows, saved | Written | Times the file's size |
|---|---|---|
| each row on its own | 5,318 MB | 185 |
| **Intel's service, as measured** | **2,315 MB** | **80** |
| each moment | 476 MB | 17 |
| each second | 440 MB | 15 |
| each minute | 68 MB | 2.4 |
| each 10 minutes | 34 MB | 1.2 |
| each hour | 30 MB | 1.0 |

The script uses the SQLite settings that write least. A program that also keeps a journal on disk writes more in every row
of the table.

### What we got

| | |
|---|---|
| Time the service ran | about 24 hours |
| `w-000000.db` | 28,786,688 bytes |
| Written to it | 2,315,423,744 bytes, 80 times its size |
| Rows | about 646,000 |
| Events counted / lost | 9,498,304 / 0 |
| Windows' own counter, a few minutes later | 2,337,750,996 bytes in 573,679 writes |

Our setup differed in two ways. We blocked the network with Windows Firewall instead of disconnecting it. We also ran
WearWarden and a script that copied the databases every ten minutes; neither writes to Intel's files.

### Clean up

Go back to the snapshot or delete the virtual machine. On a normal PC, uninstall "Intel(R) Computing Improvement Program" in
Windows Settings, under Installed apps.

## Share a result

Open an issue with the program's version, your Windows build, processor, hours measured, file sizes, bytes written and
events lost.
