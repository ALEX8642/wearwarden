# Run elevated: checks what setup-data.ps1 makes of folders it finds. Exits 1 on failure.
$ErrorActionPreference = 'Stop'
$base = Join-Path $env:TEMP "ww-setup-$([guid]::NewGuid())"
New-Item -ItemType Directory $base | Out-Null
$script = Join-Path $PSScriptRoot 'setup-data.ps1'
$config = '{"user_sid":"S-1-5-21-1-2-3-1001","silent_updates":false}'
$failed = 0

function Setup($dir) {
    # Finding the user can fail with nobody signed in; the folder is made before that.
    powershell -NoProfile -ExecutionPolicy Bypass -File $script -Dir $dir *> $null
}
function Check($what, $ok) {
    if ($ok) { "ok    $what" } else { "FAIL  $what"; $script:failed++ }
}
function Locked($dir) {
    $acl = Get-Acl -LiteralPath $dir
    $sid = [Security.Principal.SecurityIdentifier]
    $who = $acl.GetAccessRules($true, $true, $sid).IdentityReference.Value | Sort-Object -Unique
    $acl.AreAccessRulesProtected -and $acl.GetOwner($sid).Value -eq 'S-1-5-32-544' -and
        "$who" -eq 'S-1-5-18 S-1-5-32-544'
}
function Aside($dir) { @(Get-ChildItem $base -Directory -Filter "$(Split-Path $dir -Leaf).untrusted-*").Count }

$new = Join-Path $base 'new'
Setup $new
Check 'a new folder is locked' (Locked $new)

[IO.File]::WriteAllText("$new\config.json", $config)
Setup $new
Check 'an upgrade keeps the folder and its user' ((Get-Content -Raw "$new\config.json") -match '1-2-3-1001' -and (Aside $new) -eq 0)

# Owned by admins, as after the old race, but with a rule and a file someone else left.
$open = Join-Path $base 'open'
New-Item -ItemType Directory $open | Out-Null
icacls $open /setowner '*S-1-5-32-544' /Q | Out-Null
icacls $open /grant '*S-1-5-32-545:(OI)(CI)F' /Q | Out-Null
[IO.File]::WriteAllText("$open\update-setup.exe", 'planted')
Setup $open
Check 'a folder others could write to is replaced' ((Locked $open) -and (Aside $open) -eq 1 -and -not (Test-Path "$open\update-setup.exe"))

$target = Join-Path $base 'target'
$link = Join-Path $base 'link'
New-Item -ItemType Directory $target | Out-Null
New-Item -ItemType Junction -Path $link -Target $target | Out-Null
Setup $link
Check 'a link is replaced, not followed' ((Locked $link) -and -not (Locked $target))

Check 'nothing half-made is left' (@(Get-ChildItem $base -Directory -Filter '*.new-*').Count -eq 0)
[IO.Directory]::GetDirectories($base, '*.untrusted-*') + $link | ForEach-Object { cmd /c rmdir /s /q "$_" }
Remove-Item -Recurse -Force $base
exit [int]($failed -gt 0)
