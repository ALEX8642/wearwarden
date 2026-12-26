# Run elevated by the installer: a data folder only SYSTEM and admins can touch, and the config.
param([string]$SilentUpdates = 'false', [string]$Dir = (Join-Path $env:ProgramData 'WearWarden'))
$ErrorActionPreference = 'Stop'
# Only Windows' own modules: a user's folder must not supply code to this elevated script.
$env:PSModulePath = "$PSHOME\Modules"
$sidType = [Security.Principal.SecurityIdentifier]
$trusted = 'S-1-5-18', 'S-1-5-32-544'

# Only a folder this script made is kept: owned by admins, with no one else ever let in. A link, or
# a folder someone made in advance, is moved aside, never followed or deleted.
function Test-Ours {
    if ((Get-Item -LiteralPath $Dir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { return $false }
    $acl = Get-Acl -LiteralPath $Dir
    $others = $acl.GetAccessRules($true, $true, $sidType) | Where-Object { $_.IdentityReference.Value -notin $trusted }
    $acl.AreAccessRulesProtected -and $acl.GetOwner($sidType).Value -in $trusted -and -not $others
}
if ((Test-Path -LiteralPath $Dir) -and -not (Test-Ours)) {
    [IO.Directory]::Move($Dir, "$Dir.untrusted-$([guid]::NewGuid())")
}
if (-not (Test-Path -LiteralPath $Dir)) {
    # Made locked under a name nobody can guess, then renamed. The rename fails if someone takes
    # the real name first, so there is no moment at which another user can own it.
    $acl = New-Object Security.AccessControl.DirectorySecurity
    $acl.SetSecurityDescriptorSddlForm('O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)')
    $new = "$Dir.new-$([guid]::NewGuid())"
    [IO.Directory]::CreateDirectory($new, $acl) | Out-Null
    [IO.Directory]::Move($new, $Dir)
}

# An upgrade keeps the user already chosen: it may run with nobody at the console.
$path = Join-Path $Dir 'config.json'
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
