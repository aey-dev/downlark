; Per-user setup for Downlark. Built by .github/workflows/release.yml:
;   ISCC /DAppVersion=1.2.3 /DSourceDir=<installed layout> /DOutputDir=<folder> installer\downlark.iss
; Internal names keep the old "MyDownloadManager" identity so existing copies are upgraded in place.

#ifndef AppVersion
  #error AppVersion is required
#endif
#ifndef SourceDir
  #error SourceDir is required
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif
; The identities below are only overridden to try the setup next to a real installation.
#ifndef SetupId
  #define SetupId "MyDownloadManager"
#endif
#ifndef DisplayName
  #define DisplayName "Downlark"
#endif
#ifndef Aumid
  #define Aumid "com.mydownloadmanager.app"
#endif
#ifndef HostId
  #define HostId "com.mydownloadmanager.host"
#endif
#define AppExe "my-download-manager.exe"
#define HostExe "mdm-native-host.exe"
#define ProjectUrl "https://github.com/aey-dev/downlark"

[Setup]
AppId={#SetupId}
AppName={#DisplayName}
AppVersion={#AppVersion}
AppVerName={#DisplayName} {#AppVersion}
AppPublisher=Downlark Contributors
AppPublisherURL={#ProjectUrl}
AppSupportURL={#ProjectUrl}/issues
VersionInfoVersion={#AppVersion}
UninstallDisplayName={#DisplayName}
UninstallDisplayIcon={app}\{#AppExe}
DefaultDirName={localappdata}\Programs\{#SetupId}
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
; The app hides to the tray instead of closing, so it has to be closed by force; downloads resume.
; A native host in use is renamed instead (see MoveAside) and exits by itself.
CloseApplications=force
CloseApplicationsFilter={#AppExe}
RestartApplications=no
SetupIconFile=..\app\icons\app.ico
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename=Downlark-Setup-x64

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "tr"; MessagesFile: "compiler:Languages\Turkish.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"

[InstallDelete]
; Replaced by the uninstaller of this setup. "extension" stays: a browser may have it loaded.
Type: files; Name: "{app}\uninstall-app.ps1"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Excludes: "\*.exe,\uninstall-app.ps1,\portable.txt,\PORTABLE-README.txt"; Flags: ignoreversion recursesubdirs
Source: "{#SourceDir}\{#HostExe}"; DestDir: "{app}"; Flags: ignoreversion; BeforeInstall: MoveAside('{#HostExe}')
Source: "{#SourceDir}\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion; BeforeInstall: MoveAside('{#AppExe}')

[Icons]
Name: "{userprograms}\{#DisplayName}"; Filename: "{app}\{#AppExe}"; WorkingDir: "{app}"
Name: "{userdesktop}\{#DisplayName}"; Filename: "{app}\{#AppExe}"; WorkingDir: "{app}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\{#Aumid}"; ValueType: string; ValueName: "DisplayName"; ValueData: "{#DisplayName}"; Flags: uninsdeletekey

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#DisplayName}}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Left by the in-app updater, which adds files this setup does not know about.
Type: files; Name: "{app}\*.old.exe"
Type: files; Name: "{app}\uninstall-app.ps1"
Type: files; Name: "{app}\app.ico"
Type: filesandordirs; Name: "{app}\extension"
Type: dirifempty; Name: "{app}"

[Code]
const
  HostName = '{#HostId}';
  OldUninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#SetupId}';
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  ApprovedRunKey = 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run';
  RunValue = '{#SetupId}';

var
  AppBackup, HostBackup: String;

{ A running .exe cannot be overwritten but can be renamed, as in the in-app updater. }
procedure MoveAside(Name: String);
var
  Target, Backup: String;
begin
  Target := ExpandConstant('{app}\') + Name;
  if not FileExists(Target) then
    Exit;
  Backup := Target + '.' + GetDateTimeString('yyyymmddhhnnsszzz', #0, #0) + '.old.exe';
  if not RenameFile(Target, Backup) then
    Exit;
  if Name = '{#AppExe}' then
    AppBackup := Backup
  else
    HostBackup := Backup;
end;

procedure RestoreIfMissing(Name, Backup: String);
var
  Target: String;
begin
  if Backup = '' then
    Exit;
  Target := ExpandConstant('{app}\') + Name;
  if not FileExists(Target) then
    RenameFile(Backup, Target);
end;

procedure DeleteOldBinaries;
var
  Found: TFindRec;
  Dir: String;
begin
  Dir := ExpandConstant('{app}\');
  if FindFirst(Dir + '*.old.exe', Found) then
  try
    repeat
      DeleteFile(Dir + Found.Name);
    until not FindNext(Found);
  finally
    FindClose(Found);
  end;
end;

{ Drops the entry of install-app.ps1 for this folder, so Installed Apps lists one copy. }
procedure RemoveOldUninstallEntry;
var
  Location: String;
begin
  if RegQueryStringValue(HKCU, OldUninstallKey, 'InstallLocation', Location) and
     (CompareText(RemoveBackslashUnlessRoot(Location), ExpandConstant('{app}')) = 0) then
    RegDeleteKeyIncludingSubkeys(HKCU, OldUninstallKey);
end;

procedure RemoveOldShortcut(Folder: String);
var
  Path: String;
  Shell, Shortcut: Variant;
begin
  Path := Folder + '\My Download Manager.lnk';
  if not FileExists(Path) then
    Exit;
  try
    Shell := CreateOleObject('WScript.Shell');
    Shortcut := Shell.CreateShortcut(Path);
    if CompareText(Shortcut.TargetPath, ExpandConstant('{app}\{#AppExe}')) = 0 then
      DeleteFile(Path);
  except
    Log('Old shortcut not checked: ' + GetExceptionMessage);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    AppBackup := '';
    HostBackup := '';
    DeleteOldBinaries;
    RemoveOldUninstallEntry;
    RemoveOldShortcut(ExpandConstant('{userdesktop}'));
    RemoveOldShortcut(ExpandConstant('{userprograms}'));
  end;
end;

procedure DeinitializeSetup;
begin
  { Only set when the installation stopped halfway. }
  RestoreIfMissing('{#AppExe}', AppBackup);
  RestoreIfMissing('{#HostExe}', HostBackup);
end;

procedure StopProcess(Name: String);
var
  Locator, Service, Processes, Process: Variant;
  Path: String;
  I: Integer;
begin
  Path := ExpandConstant('{app}\') + Name;
  try
    Locator := CreateOleObject('WbemScripting.SWbemLocator');
    Service := Locator.ConnectServer('.', 'root\CIMV2');
    Processes := Service.ExecQuery('SELECT * FROM Win32_Process WHERE Name = "' + Name + '"');
    for I := 0 to Processes.Count - 1 do
    begin
      Process := Processes.ItemIndex(I);
      if not VarIsNull(Process.ExecutablePath) then
        if CompareText(Process.ExecutablePath, Path) = 0 then
          Process.Terminate();
    end;
  except
    Log('Process not stopped: ' + GetExceptionMessage);
  end;
end;

function ManifestIsOurs(Manifest: String): Boolean;
var
  Raw: AnsiString;
  Host: String;
begin
  Host := ExpandConstant('{app}\{#HostExe}');
  StringChangeEx(Host, '\', '\\', True);
  Result := LoadStringFromFile(Manifest, Raw) and
    (Pos(Lowercase(Host), Lowercase(UTF8Decode(Raw))) > 0);
end;

procedure RemoveHostKey(Browser, Manifest: String);
var
  Key, Current: String;
begin
  Key := 'Software\' + Browser + '\NativeMessagingHosts\' + HostName;
  if RegQueryStringValue(HKCU, Key, '', Current) and (CompareText(Current, Manifest) = 0) then
    RegDeleteKeyIncludingSubkeys(HKCU, Key);
end;

procedure UnregisterHost;
var
  Dir, Manifest: String;
begin
  Dir := ExpandConstant('{localappdata}\my-download-manager');

  Manifest := Dir + '\' + HostName + '.json';
  if ManifestIsOurs(Manifest) then
  begin
    RemoveHostKey('Mozilla', Manifest);
    RemoveHostKey('LibreWolf', Manifest);
    RemoveHostKey('Waterfox', Manifest);
    DeleteFile(Manifest);
  end;

  Manifest := Dir + '\' + HostName + '.chromium.json';
  if ManifestIsOurs(Manifest) then
  begin
    RemoveHostKey('Google\Chrome', Manifest);
    RemoveHostKey('Chromium', Manifest);
    RemoveHostKey('Microsoft\Edge', Manifest);
    RemoveHostKey('BraveSoftware\Brave-Browser', Manifest);
    RemoveHostKey('BraveSoftware\Brave-Browser-Beta', Manifest);
    RemoveHostKey('BraveSoftware\Brave-Browser-Nightly', Manifest);
    RemoveHostKey('Vivaldi', Manifest);
    DeleteFile(Manifest);
  end;

  RemoveDir(Dir);
end;

procedure RemoveAutostart;
var
  Command: String;
begin
  if RegQueryStringValue(HKCU, RunKey, RunValue, Command) and
     (Pos(Lowercase(ExpandConstant('{app}\{#AppExe}')), Lowercase(Command)) > 0) then
  begin
    RegDeleteValue(HKCU, RunKey, RunValue);
    RegDeleteValue(HKCU, ApprovedRunKey, RunValue);
  end;
end;

{ Settings and the download list in %APPDATA%\my-download-manager are kept on purpose. }
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    { Browsers restart the host while it is registered, so the registration goes first. }
    UnregisterHost;
    RemoveAutostart;
    StopProcess('{#AppExe}');
    StopProcess('{#HostExe}');
    Sleep(500);
  end;
end;
