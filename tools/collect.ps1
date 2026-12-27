# WearWarden: collects what is needed to look at a test PC. Read-only; sends nothing.
# Run in PowerShell as administrator:
#   powershell -ExecutionPolicy Bypass -File .\tools\collect.ps1
param([string]$Out = [Environment]::GetFolderPath('Desktop'))
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators')
if (-not $admin) { 'Please run this as administrator: the history can only be read by one.'; return }
$name = "wearwarden-data-$(Get-Date -Format yyyyMMdd-HHmm)"
$dir = Join-Path $env:TEMP $name
New-Item -ItemType Directory -Force $dir | Out-Null

function Save($file, [scriptblock]$what) {
  try { & $what 2>&1 | Out-String -Width 400 | Set-Content -Encoding UTF8 (Join-Path $dir $file) }
  catch { "failed: $_" | Set-Content -Encoding UTF8 (Join-Path $dir $file) }
}

Save 'pc.txt' {
  $os = Get-CimInstance Win32_OperatingSystem
  "now $(Get-Date -Format s)  booted $($os.LastBootUpTime.ToString('s'))"
  "$($os.Caption) build $($os.BuildNumber)  memory $([int]($os.TotalVisibleMemorySize/1MB)) GB"
  (Get-CimInstance Win32_Processor).Name
  Get-PhysicalDisk | Format-Table FriendlyName, MediaType, BusType, @{n='GB';e={[int]($_.Size/1GB)}}
}
Save 'app.txt' {
  Get-Service WearWarden | Format-List Name, Status, StartType
  Get-Process wearwarden*, churn -ErrorAction SilentlyContinue | Format-Table Name, Id, StartTime, CPU, HandleCount,
    @{n='NowMB';e={[int]($_.WorkingSet64/1MB)}}, @{n='PrivateMB';e={[int]($_.PrivateMemorySize64/1MB)}}, @{n='PeakMB';e={[int]($_.PeakWorkingSet64/1MB)}} -AutoSize
  Get-ChildItem "$env:ProgramFiles\WearWarden" -Filter *.exe | Get-FileHash | Format-Table Hash, Path -AutoSize
}
Save 'top.json' {
  $p = New-Object IO.Pipes.NamedPipeClientStream('.', 'wearwarden', 'InOut')
  try {
    $p.Connect(5000)
    $b = [Text.Encoding]::UTF8.GetBytes('"GetTop"')
    $p.Write([BitConverter]::GetBytes([int]$b.Length), 0, 4); $p.Write($b, 0, $b.Length); $p.Flush()
    $r = New-Object IO.BinaryReader($p); $n = $r.ReadInt32()
    [Text.Encoding]::UTF8.GetString($r.ReadBytes($n))
  } finally { $p.Dispose() }
}
Save 'events.txt' {
  $since = (Get-Date).AddDays(-7)
  '--- WearWarden service and crashes'
  Get-WinEvent -FilterHashtable @{LogName='System'; ProviderName='Service Control Manager'; StartTime=$since} -ErrorAction SilentlyContinue |
    Where-Object Message -match 'wearwarden' | Format-List TimeCreated, Id, Message
  Get-WinEvent -FilterHashtable @{LogName='Application'; Id=1000,1001,1002; StartTime=$since} -ErrorAction SilentlyContinue |
    Where-Object Message -match 'wearwarden' | Format-List TimeCreated, Id, Message
  '--- Defender, about WearWarden only'
  Get-MpThreatDetection -ErrorAction SilentlyContinue | Where-Object { "$($_.Resources)" -match 'wearwarden' } | Format-List InitialDetectionTime, ThreatID, Resources
  '--- start, stop, sleep and wake'
  Get-WinEvent -FilterHashtable @{LogName='System'; Id=1,41,42,107,506,507,1074,6005,6006,6008; StartTime=$since} -ErrorAction SilentlyContinue |
    Where-Object ProviderName -match 'Kernel-Power|Power-Troubleshooter|EventLog|User32' | Sort-Object TimeCreated | Format-Table TimeCreated, Id, ProviderName -AutoSize
}

# The service may save while we copy: take the history again if it changed or a save was under way.
$data = Join-Path ([Environment]::GetFolderPath('CommonApplicationData')) 'WearWarden'
$db = Join-Path $data 'history.db'
$copied = $false
foreach ($try in 1..10) {
  $before = (Get-Item $db -ErrorAction SilentlyContinue).LastWriteTimeUtc
  $busy = Test-Path "$db-journal"
  Copy-Item -Recurse -Force $data "$dir\service" -ErrorAction SilentlyContinue -ErrorVariable e1
  $after = (Get-Item $db -ErrorAction SilentlyContinue).LastWriteTimeUtc
  if ($before -and (Test-Path "$dir\service\history.db") -and -not $busy -and -not (Test-Path "$db-journal") -and $before -eq $after) { $copied = $true; break }
  Remove-Item -Recurse -Force "$dir\service" -ErrorAction SilentlyContinue
  Start-Sleep 2
}

# The app's user may not be the administrator running this.
$user = $HOME
try {
  $sid = (Get-Content "$data\config.json" -Raw | ConvertFrom-Json).user_sid
  $user = (Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$sid" -ErrorAction Stop).ProfileImagePath
} catch { }
Copy-Item -Recurse "$user\AppData\Roaming\WearWarden" "$dir\tray" -ErrorAction SilentlyContinue -ErrorVariable e2
foreach ($from in @($HOME, $user) | Select-Object -Unique) {
  Copy-Item "$from\ww-churn.log" (Join-Path $dir "ww-churn-$(Split-Path $from -Leaf).log") -ErrorAction SilentlyContinue
}
"history copied while idle: $copied", "$e1 $e2" | Set-Content -Encoding UTF8 "$dir\copy-errors.txt"

$zip = Join-Path $Out "$name.zip"
Compress-Archive -Path "$dir\*" -DestinationPath $zip -Force
Remove-Item -Recurse -Force $dir
"Saved $zip - look through it, then send it."
