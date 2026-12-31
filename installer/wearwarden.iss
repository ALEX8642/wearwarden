; Build: cargo build --release, then ISCC installer\wearwarden.iss
#define Version "0.5.0"

[Setup]
AppId={{6B0C2F1E-6C3A-4C1B-9A52-7D0D2B5E9A41}
AppName=WearWarden
AppVersion={#Version}
DefaultDirName={autopf}\WearWarden
; The service runs as SYSTEM, so its program must be where only admins can change it.
DisableDirPage=yes
UsePreviousAppDir=no
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\target\installer
OutputBaseFilename=wearwarden-{#Version}-setup
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\wearwarden-tray.exe
LicenseFile=..\LICENSE
; Shown before anything is installed.
InfoBeforeFile=..\PRIVACY.md
VersionInfoVersion={#Version}
VersionInfoProductName=WearWarden
; Setup closes the tray itself: Windows' way asks it to close, waits half a minute, and fails.
CloseApplications=no

[Tasks]
Name: "startmenu"; Description: "Add WearWarden to the Start menu"
Name: "online"; Description: "Once a day, look for updates and download the list of known programs (from GitHub)"
Name: "silentupdates"; Description: "Install updates automatically (signed releases only)"; Flags: unchecked

[Files]
Source: "..\target\release\wearwarden-service.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\wearwarden-tray.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\icon-256.png"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\WearWarden"; Filename: "{app}\wearwarden-tray.exe"; AppUserModelID: "WearWarden"; Tasks: startmenu

[InstallDelete]
; Older versions did this part with a script.
Type: files; Name: "{app}\setup-data.ps1"
; Unticked when installing over a version that added it.
Type: files; Name: "{autoprograms}\WearWarden.lnk"; Tasks: not startmenu

[Registry]
Root: HKLM; Subkey: "SOFTWARE\Classes\AppUserModelId\WearWarden"; ValueType: string; ValueName: "DisplayName"; ValueData: "WearWarden"; Flags: uninsdeletekey
Root: HKLM; Subkey: "SOFTWARE\Classes\AppUserModelId\WearWarden"; ValueType: string; ValueName: "IconUri"; ValueData: "{app}\icon-256.png"
Root: HKLM; Subkey: "SOFTWARE\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "WearWarden"; ValueData: """{app}\wearwarden-tray.exe"""; Flags: uninsdeletevalue

Root: HKLM; Subkey: "SOFTWARE\WearWarden"; ValueType: string; ValueName: "Online"; ValueData: "{code:Online}"; Flags: uninsdeletekey

[Run]
Filename: "{app}\wearwarden-tray.exe"; Description: "Start WearWarden"; Flags: nowait postinstall skipifsilent runasoriginaluser
; Without a wizard there is no box to tick. An update the service installs runs where no one could see the tray.
Filename: "{app}\wearwarden-tray.exe"; Flags: nowait runasoriginaluser; Check: SilentOnDesktop

[UninstallDelete]
Type: files; Name: "{app}\wearwarden-tray.old"

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM wearwarden-tray.exe"; Flags: runhidden; RunOnceId: "tray"
Filename: "{sys}\sc.exe"; Parameters: "delete WearWarden"; Flags: runhidden; RunOnceId: "delete"
Filename: "{sys}\logman.exe"; Parameters: "stop wearwarden-inspect -ets"; Flags: runhidden; RunOnceId: "trace"

[Code]
{ The tray acts on "off" once for each time setup runs. }
function Online(Param: String): String;
begin
  if WizardIsTaskSelected('online') then Result := 'on ' else Result := 'off ';
  Result := Result + GetDateTimeString('yyyy-mm-dd hh:nn:ss', '-', ':');
end;

function Run(const Program_, Params: String): Boolean;
var Code: Integer;
begin
  Result := Exec(ExpandConstant(Program_), Params, '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
  if not Result then Log('failed: ' + Program_ + ' ' + Params);
end;

function GetCurrentProcessId: DWORD; external 'GetCurrentProcessId@kernel32.dll stdcall';
function ProcessIdToSessionId(Process: DWORD; var Session: DWORD): Integer;
  external 'ProcessIdToSessionId@kernel32.dll stdcall';

{ Services run in session 0, people in the others. }
function OnDesktop: Boolean;
var Session: DWORD;
begin
  Result := (ProcessIdToSessionId(GetCurrentProcessId, Session) <> 0) and (Session <> 0);
end;

function SilentOnDesktop: Boolean;
begin
  Result := WizardSilent and OnDesktop;
end;

{ "net stop" waits until the service has stopped; "sc stop" only asks. }
procedure StopService;
begin
  if Run('{sys}\net.exe', 'stop WearWarden') then Sleep(1000);
end;

{ Windows does not let a running program's file be opened for writing. }
function ServiceFileFree: Boolean;
var Exe: String; F: TFileStream;
begin
  Exe := ExpandConstant('{app}\wearwarden-service.exe');
  Result := True;
  if not FileExists(Exe) then exit;
  try
    F := TFileStream.Create(Exe, fmOpenReadWrite or fmShareDenyNone);
    F.Free;
  except
    Result := False;
  end;
end;

function ServiceStopped: Boolean;
var Tries: Integer;
begin
  StopService;
  Result := ServiceFileFree;
  for Tries := 1 to 20 do
  begin
    if Result then exit;
    Sleep(500);
    Result := ServiceFileFree;
  end;
  Log('the service is still running');
end;

{ Until the new version is in place: if setup ends before that, the old one goes on. }
var Interrupted, TrayWasOpen: Boolean;

{ An update the service installs cannot start the tray where anyone would see it. A running program can
  be renamed, though, so the old one goes on until it sees the new one and starts it. }
function TrayMovedAside: Boolean;
var Tray, Old: String;
begin
  Tray := ExpandConstant('{app}\wearwarden-tray.exe');
  Old := ExpandConstant('{app}\wearwarden-tray.old');
  DeleteFile(Old);
  Result := not FileExists(Tray) or RenameFile(Tray, Old);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  Interrupted := True;
  if OnDesktop then
  begin
    if Run('{sys}\taskkill.exe', '/F /IM wearwarden-tray.exe') then TrayWasOpen := True;
  end
  else if not TrayMovedAside then
  begin
    { Leave all as it is: the next daily check tries again. }
    Result := 'An older tray app is still running.';
    exit;
  end;
  if not ServiceStopped then
    Result := 'The WearWarden service could not be stopped. Restart Windows, then run this again.';
end;

procedure CurStepChanged(Step: TSetupStep);
var Silent, Exe: String;
begin
  if Step <> ssPostInstall then exit;
  Interrupted := False;
  if WizardIsTaskSelected('silentupdates') then Silent := ' --silent-updates' else Silent := '';
  if not Run('{app}\wearwarden-service.exe',
      '--prepare --data "' + ExpandConstant('{commonappdata}\WearWarden') + '"' + Silent) then
  begin
    SuppressibleMsgBox('WearWarden could not secure its data folder, so the service was not installed.',
      mbCriticalError, MB_OK, IDOK);
    exit;
  end;
  Exe := '\"' + ExpandConstant('{app}\wearwarden-service.exe') + '\"';
  Run('{sys}\sc.exe', 'create WearWarden binPath= "' + Exe + '" start= auto DisplayName= "WearWarden"');
  Run('{sys}\sc.exe', 'config WearWarden binPath= "' + Exe + '" start= auto');
  Run('{sys}\sc.exe', 'failure WearWarden reset= 86400 actions= restart/60000/restart/60000//');
  Run('{sys}\sc.exe', 'start WearWarden');
end;

procedure DeinitializeSetup;
var Code: Integer;
begin
  if not Interrupted then exit;
  if not FileExists(ExpandConstant('{app}\wearwarden-tray.exe')) then
    RenameFile(ExpandConstant('{app}\wearwarden-tray.old'), ExpandConstant('{app}\wearwarden-tray.exe'));
  Run('{sys}\sc.exe', 'start WearWarden');
  if TrayWasOpen and OnDesktop then
    ExecAsOriginalUser(ExpandConstant('{app}\wearwarden-tray.exe'), '', '', SW_SHOWNORMAL, ewNoWait, Code);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if (Step = usUninstall) and not ServiceStopped then
  begin
    SuppressibleMsgBox('The WearWarden service could not be stopped, so nothing was removed. Restart Windows, then try again.',
      mbCriticalError, MB_OK, IDOK);
    Abort;
  end;
  if (Step = usPostUninstall) and not UninstallSilent then
    if MsgBox('Also delete WearWarden''s recorded history?', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      DelTree(ExpandConstant('{commonappdata}\WearWarden'), True, True, True);
end;
