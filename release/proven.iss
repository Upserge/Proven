; The installer. It installs for one person, without administrator rights, and also does the updates: then it runs
; silently while the app is open. release/installer.ps1 builds it.
#ifndef Version
  #error Give the version: /DVersion=1.2.3
#endif
#ifndef Programs
  #define Programs "..\target\release"
#endif

[Setup]
; Never change this. It is how Windows and later installers find what is installed.
AppId={{6E0C0E0B-5C0B-4F0C-9C39-3D1F7B1A9B52}
AppName=Proven
AppVersion={#Version}
AppVerName=Proven {#Version}
AppPublisher=The Proven project
AppPublisherURL=https://github.com/Upserge/Proven
VersionInfoVersion={#Version}
DefaultDirName={autopf}\Proven
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
DisableDirPage=yes
DisableProgramGroupPage=yes
; Programs that run are renamed below, so they can go on.
CloseApplications=no
RestartApplications=no
SetupMutex=ProvenSetup
SetupIconFile=..\crates\window\ui\icon.ico
UninstallDisplayIcon={app}\proven-window.exe
UninstallDisplayName=Proven
WizardStyle=modern dynamic
SolidCompression=yes
OutputBaseFilename=Proven-Setup

[Files]
Source: "{#Programs}\proven-window.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Programs}\proven-engine.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Programs}\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Programs}\THIRD-PARTY-LICENCES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Programs}\RUST-LICENCES.html"; DestDir: "{app}"; Flags: ignoreversion
; Last. The app takes it as the sign that everything else is there.
Source: "{#Programs}\installed-version.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Proven"; Filename: "{app}\proven-window.exe"

[Registry]
; The app makes this one itself, for its notifications.
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\Proven"; Flags: dontcreatekey uninsdeletekey

[Run]
Filename: "{app}\proven-window.exe"; Description: "Open Proven"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\*.old"

[Code]
var
  { The new name of each program that was there, or nothing. }
  OldWindow, OldEngine: String;
  Installed: Boolean;

{ Windows lets a program that runs be renamed, but not replaced. It has to stay in its folder, because the app
  only trusts programs from there. }
function MakeWay(const Name: String; var Old: String): Boolean;
var
  I: Integer;
begin
  Result := not FileExists(Name);
  for I := 1 to 50 do
    if not Result then
    begin
      Old := Name + '.' + IntToStr(I) + '.old';
      if not FileExists(Old) or DeleteFile(Old) then
        Result := RenameFile(Name, Old);
    end;
  if not Result then
    Old := '';
end;

procedure PutBack(const Name, Old: String);
begin
  if Old <> '' then
  begin
    DeleteFile(Name);
    RenameFile(Old, Name);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  if not MakeWay(ExpandConstant('{app}\proven-window.exe'), OldWindow)
    or not MakeWay(ExpandConstant('{app}\proven-engine.exe'), OldEngine) then
    Result := 'The programs in ' + ExpandConstant('{app}') + ' cannot be replaced.';
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    Installed := True;
end;

{ After a failure the earlier version is there again. }
procedure DeinitializeSetup();
begin
  if not Installed then
  begin
    if OldWindow <> '' then
      PutBack(ExpandConstant('{app}\proven-window.exe'), OldWindow);
    if OldEngine <> '' then
      PutBack(ExpandConstant('{app}\proven-engine.exe'), OldEngine);
  end;
end;

function InitializeUninstall(): Boolean;
begin
  Result := True;
  while Result and CheckForMutexes('ProvenWindow') do
    Result := not UninstallSilent
      and (MsgBox('Close Proven to uninstall it.', mbError, MB_RETRYCANCEL) = IDRETRY);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Code: Integer;
  Own: String;
begin
  if CurUninstallStep = usUninstall then
    { Ends chats that still run. If that fails, its file stays behind. }
    Exec(ExpandConstant('{app}\proven-engine.exe'), '--stop', '', SW_HIDE, ewWaitUntilTerminated, Code);
  if CurUninstallStep = usPostUninstall then
  begin
    Own := ExpandConstant('{localappdata}\Proven');
    if not UninstallSilent and DirExists(Own) then
      if MsgBox('Delete the chats, notes and settings that Proven saved too?', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
        DelTree(Own, True, True, True);
  end;
end;
