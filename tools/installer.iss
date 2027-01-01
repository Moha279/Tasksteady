; The installer people download. GitHub builds it for each version, see .github/workflows/release.yml.
; One click on Install, for this user only, then Tasksteady opens. The data in %APPDATA%\Tasksteady is not touched.
#ifndef Version
  #define Version "0.0.0"
#endif
#ifndef Name
  #define Name "Tasksteady"
#endif
#ifndef Exe
  #define Exe "..\target\release\tasksteady.exe"
#endif

[Setup]
AppId={#Name}
AppName={#Name}
AppVersion={#Version}
AppPublisherURL=https://github.com/Moha279/Tasksteady
DefaultDirName={localappdata}\Programs\{#Name}
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableFinishedPage=yes
; Windows would ask before closing Tasksteady for an update. The code below closes it without a question.
CloseApplications=no
SetupIconFile=..\dist\tasksteady.ico
UninstallDisplayIcon={app}\tasksteady.ico
OutputDir=..\dist
OutputBaseFilename=Tasksteady-Setup
WizardStyle=modern

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\tasksteady.ico"; DestDir: "{app}"
Source: "..\dist\third-party.txt"; DestDir: "{app}"
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "licence.txt"

[Icons]
Name: "{userprograms}\{#Name}"; Filename: "{app}\tasksteady.exe"; WorkingDir: "{app}"; IconFilename: "{app}\tasksteady.ico"

[Registry]
; "Start with Windows" is set in the app. Remove it together with the app.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "{#Name}"; ValueType: none; Flags: uninsdeletevalue dontcreatekey

[Run]
Filename: "{app}\tasksteady.exe"; Flags: nowait skipifsilent

[UninstallRun]
; Quit this copy first, or its file cannot be deleted.
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "{code:QuitCommand}"; Flags: runhidden; RunOnceId: "Quit"

[Code]
{ Ends only the Tasksteady in this folder. It is asked to quit first, so it saves a running session; the event
  name is an FNV-1a 64-bit hash of the lowercase path, matching quit_event_name in src/win.rs. A version that
  does not listen, or does not answer, is stopped after that.
  An apostrophe in the user's name must not end the text early. }
function QuitCommand(Param: String): String;
var
  Path: String;
begin
  Path := ExpandConstant('{app}\tasksteady.exe');
  StringChangeEx(Path, '''', '''''', True);
  Result := '-NoProfile -Command "$p = Get-Process tasksteady -ErrorAction Ignore | Where-Object Path -eq ''' + Path +
    '''; if ($p) { try { $h = [bigint]::Parse(''14695981039346656037''); $m = [bigint]::Pow(2, 64); ' +
    'foreach ($b in [Text.Encoding]::UTF8.GetBytes(''' + Path + '''.ToLowerInvariant())) { $h = (($h -bxor $b) * 1099511628211) % $m }; ' +
    '$null = [Threading.EventWaitHandle]::OpenExisting(''Local\Tasksteady quit '' + ([uint64]$h).ToString(''x16'')).Set(); ' +
    '$p | Wait-Process -Timeout 10 -ErrorAction Ignore } catch {}; ' +
    '$p | Where-Object { -not $_.HasExited } | Stop-Process -Force -PassThru | Wait-Process -Timeout 10 }"';
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  { Named in full: a powershell.exe lying beside the downloaded installer must not run instead. }
  if not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), QuitCommand(''), '', SW_HIDE, ewWaitUntilTerminated, Code) then
    Log('QuitCommand could not start PowerShell (code ' + IntToStr(Code) + ')')
  else if Code <> 0 then
    Log('QuitCommand exited with code ' + IntToStr(Code));
  Result := '';
end;
