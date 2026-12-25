# Run elevated by the installer: a data folder only SYSTEM and admins can touch, and the config.
param([string]$SilentUpdates = 'false')
$ErrorActionPreference = 'Stop'
$dir = Join-Path $env:ProgramData 'WearWarden'
if (Test-Path $dir) {
    # A folder someone else made in advance is not trusted.
    $owner = (Get-Acl $dir).GetOwner([Security.Principal.SecurityIdentifier]).Value
    if ($owner -notin 'S-1-5-18', 'S-1-5-32-544') { Remove-Item -Recurse -Force $dir }
}
New-Item -ItemType Directory -Force $dir | Out-Null
icacls $dir /setowner '*S-1-5-32-544' /T /Q | Out-Null
icacls $dir /inheritance:r /grant '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' /Q | Out-Null
$user = (Get-CimInstance Win32_ComputerSystem).UserName
$sid = if ($user) { ([Security.Principal.NTAccount]$user).Translate([Security.Principal.SecurityIdentifier]).Value } else { '' }
$config = @{ user_sid = $sid; silent_updates = ($SilentUpdates -eq 'true') } | ConvertTo-Json
[IO.File]::WriteAllText((Join-Path $dir 'config.json'), $config)
