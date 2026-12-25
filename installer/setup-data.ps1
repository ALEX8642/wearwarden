# Run elevated by the installer: a data folder only SYSTEM and admins can touch, and the config.
param([string]$SilentUpdates = 'false')
$ErrorActionPreference = 'Stop'
# Only Windows' own modules: a user's folder must not supply code to this elevated script.
$env:PSModulePath = "$PSHOME\Modules"
$dir = Join-Path $env:ProgramData 'WearWarden'
if (Test-Path -LiteralPath $dir) {
    # A link, or a folder someone else made in advance, is moved aside, never followed or deleted.
    $item = Get-Item -LiteralPath $dir -Force
    $owner = (Get-Acl -LiteralPath $dir).GetOwner([Security.Principal.SecurityIdentifier]).Value
    $link = $item.Attributes -band [IO.FileAttributes]::ReparsePoint
    if ($link -or $owner -notin 'S-1-5-18', 'S-1-5-32-544') {
        [IO.Directory]::Move($dir, "$dir.untrusted-$([guid]::NewGuid())")
    }
}
New-Item -ItemType Directory -Force $dir | Out-Null
function Invoke-Icacls {
    icacls @args /Q | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "icacls failed: $args" }
}
Invoke-Icacls $dir /setowner '*S-1-5-32-544'
Invoke-Icacls $dir /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F'
if (Get-ChildItem -LiteralPath $dir -Force) { Invoke-Icacls "$dir\*" /reset /T }

# An upgrade keeps the user already chosen: it may run with nobody at the console.
$path = Join-Path $dir 'config.json'
$sid = ''
if (Test-Path -LiteralPath $path) { $sid = (Get-Content -Raw -LiteralPath $path | ConvertFrom-Json).user_sid }
if (-not $sid) {
    $user = (Get-CimInstance Win32_ComputerSystem).UserName
    if ($user) {
        $sid = ([Security.Principal.NTAccount]$user).Translate([Security.Principal.SecurityIdentifier]).Value
    } else {
        $shell = Get-CimInstance Win32_Process -Filter "Name='explorer.exe'" | Select-Object -First 1
        if ($shell) { $sid = (Invoke-CimMethod -InputObject $shell -MethodName GetOwnerSid).Sid }
    }
}
if (-not $sid) { throw 'could not tell which user WearWarden is for' }
$config = @{ user_sid = $sid; silent_updates = ($SilentUpdates -eq 'true') } | ConvertTo-Json
[IO.File]::WriteAllText($path, $config)
