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
; Next to the ones that may run. They take their place at the very end.
Source: "{#Programs}\proven-window.exe"; DestDir: "{app}"; DestName: "proven-window.exe.new"; Flags: ignoreversion
Source: "{#Programs}\proven-engine.exe"; DestDir: "{app}"; DestName: "proven-engine.exe.new"; Flags: ignoreversion
Source: "{#Programs}\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Programs}\THIRD-PARTY-LICENCES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Programs}\RUST-LICENCES.html"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Proven"; Filename: "{app}\proven-window.exe"

[Registry]
; The app makes this one itself, for its notifications.
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\Proven"; Flags: dontcreatekey uninsdeletekey

[Run]
Filename: "{app}\proven-window.exe"; Description: "Open Proven"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\proven-window.exe"
Type: files; Name: "{app}\proven-engine.exe"
Type: files; Name: "{app}\installed-version.txt"
Type: files; Name: "{app}\*.old"

[Code]
var
  { This one asked to run again at the next sign-in, what it began could not be undone, and there was no Proven. }
  Asked, Broken, First: Boolean;

{ A virus scanner can hold a new file for a moment. }
function Rename(const Name, Other: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to 20 do
    if not Result then
    begin
      Result := RenameFile(Name, Other);
      if not Result then
        Sleep(250);
    end;
end;

{ Windows lets a program that runs be renamed, but not replaced. It has to stay in its folder, because the app
  only trusts programs from there. Old is its new name, or nothing if there was none. }
function Swap(const Name: String; var Old: String): Boolean;
var
  I: Integer;
begin
  Old := '';
  Result := True;
  if FileExists(Name) then
  begin
    I := 1;
    { One that still runs cannot be deleted. }
    while (I < 50) and FileExists(Name + '.' + IntToStr(I) + '.old') and not DeleteFile(Name + '.' + IntToStr(I) + '.old') do
      I := I + 1;
    Old := Name + '.' + IntToStr(I) + '.old';
    Result := Rename(Name, Old);
  end;
  if Result and not Rename(Name + '.new', Name) then
  begin
    Result := False;
    if Old <> '' then
      if not Rename(Old, Name) then
        Broken := True;
  end;
end;

procedure PutBack(const Name, Old: String);
begin
  if not Rename(Name, Name + '.new') then
    Broken := True
  else if Old <> '' then
    if not Rename(Old, Name) then
      Broken := True;
end;

{ The number is last. The app takes it as the sign that these programs are there. }
function SaveVersion(): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to 20 do
    if not Result then
    begin
      Result := SaveStringToFile(ExpandConstant('{app}\installed-version.txt'), '{#Version}', False);
      { Something else may be reading it. }
      if not Result then
        Sleep(250);
    end;
end;

{ All of it, or nothing. }
function SwapBoth(): Boolean;
var
  Window, Engine, OldWindow, OldEngine: String;
begin
  Window := ExpandConstant('{app}\proven-window.exe');
  Engine := ExpandConstant('{app}\proven-engine.exe');
  Result := Swap(Engine, OldEngine);
  if not Result then
    Exit;
  Result := Swap(Window, OldWindow);
  if Result and not SaveVersion() then
  begin
    Result := False;
    PutBack(Window, OldWindow);
  end;
  if not Result then
    PutBack(Engine, OldEngine);
end;

const
  AtSignIn = 'Software\Microsoft\Windows\CurrentVersion\RunOnce';

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then
  begin
    First := not FileExists(ExpandConstant('{app}\installed-version.txt'));
    { If this is cut off, by a power failure for example, it runs again when the person signs in next. Between two
      renames the app may have no program that could repair it. }
    Asked := RegWriteStringValue(HKCU, AtSignIn, 'ProvenSetup', '"' + ExpandConstant('{srcexe}') + '" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART');
  end;
  if CurStep = ssPostInstall then
    if not SwapBoth() then
      SuppressibleMsgBox('The programs in ' + ExpandConstant('{app}') + ' could not be put in place. An earlier version stays as it was. Open the installer again.',
        mbCriticalError, MB_OK, IDOK);
end;

procedure DeinitializeSetup();
begin
  if Asked then
    { Someone who stopped the first installation does not want it. An installed copy has to be whole again. }
    if First or (not Broken and FileExists(ExpandConstant('{app}\proven-window.exe'))
      and FileExists(ExpandConstant('{app}\proven-engine.exe'))) then
      RegDeleteValue(HKCU, AtSignIn, 'ProvenSetup');
end;

function InitializeUninstall(): Boolean;
begin
  Result := True;
  { An update goes on for a moment after the window has closed. }
  while Result and CheckForMutexes('ProvenWindow,ProvenSetup') do
    Result := not UninstallSilent
      and (MsgBox('Close Proven to uninstall it. If it is closed, an update is still being installed. Try again in a moment.', mbError, MB_RETRYCANCEL) = IDRETRY);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Code: Integer;
  Own: String;
begin
  if CurUninstallStep = usUninstall then
  begin
    { An installer that was cut off must not bring it back. }
    RegDeleteValue(HKCU, AtSignIn, 'ProvenSetup');
    { Ends chats that still run. If that fails, its file stays behind. }
    Exec(ExpandConstant('{app}\proven-engine.exe'), '--stop', '', SW_HIDE, ewWaitUntilTerminated, Code);
  end;
  if CurUninstallStep = usPostUninstall then
  begin
    Own := ExpandConstant('{localappdata}\Proven');
    if not UninstallSilent and DirExists(Own) then
      if MsgBox('Delete the chats, notes and settings that Proven saved too?', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
        if not DelTree(Own, True, True, True) then
          MsgBox('Some of it is still in use. Close every copy of Proven, then delete this folder yourself: ' + Own, mbError, MB_OK);
  end;
end;
