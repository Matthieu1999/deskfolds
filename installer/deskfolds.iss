; Per-user installer for deskfolds, as for ShojiScreens: no administrator rights, a Start menu
; entry (which is how Windows search finds the app), an uninstaller in Settings > Apps, and an
; optional startup entry.
;
; Build the executable first, then the installer:
;   cargo build --release
;   iscc installer\deskfolds.iss
; The installer is written to target\installer.

#define AppExe "..\target\release\deskfolds.exe"
; The version is read from Cargo.toml, so it is set in one place.
#define AppVersion ReadIni(SourcePath + "..\Cargo.toml", "package", "version", "")
#if AppVersion == ""
  #error The version was not found in Cargo.toml.
#endif

[Setup]
; Never change the AppId: it is how an update finds the installed version.
AppId={{A7AA71BB-FFFA-46A0-87C8-F0584E4A4B9E}
AppName=deskfolds
AppVersion={#AppVersion}
AppPublisher=Matthieu1999
AppPublisherURL=https://github.com/Matthieu1999/deskfolds
AppSupportURL=https://github.com/Matthieu1999/deskfolds/issues
DefaultDirName={autopf}\deskfolds
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 version 1903, as in the README's requirements.
MinVersion=10.0.18362
OutputDir=..\target\installer
OutputBaseFilename=deskfolds-Setup-{#AppVersion}
UninstallDisplayIcon={app}\deskfolds.exe
UninstallDisplayName=deskfolds
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
; deskfolds is closed with its own --quit instead, which asks it to exit cleanly.
CloseApplications=no

[CustomMessages]
StartWithWindows=Start deskfolds with Windows
Options=Options:
InstalledTitle=deskfolds is already installed
UpdateSubtitle=Setup will update it.
UpdateText=Version %1 is installed. Setup will update it to version %2.%n%nYour folders, shortcuts and settings are kept. deskfolds closes during the update.
ReinstallSubtitle=Setup will install it again.
ReinstallText=Version %1 is already installed. Setup will install it again.%n%nYour folders, shortcuts and settings are kept. deskfolds closes during the installation.
OlderTitle=A newer version is installed
OlderSubtitle=Setup would replace it with an older version.
OlderText=Version %1 is installed, which is newer than version %2 in this setup. Continue only if you want to go back to version %2.%n%nYour folders, shortcuts and settings are kept.

[Tasks]
Name: "startup"; Description: "{cm:StartWithWindows}"; GroupDescription: "{cm:Options}"

[Files]
Source: "{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; The same shortcut as Settings > Windows integration > Start menu: an update keeps it removed
; when it was removed there.
Name: "{autoprograms}\deskfolds"; Filename: "{app}\deskfolds.exe"; Comment: "Tiny foldable shortcut panels for the desktop"; Check: WantsStartMenu

[Registry]
; The same value as Start with Windows in deskfolds.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "deskfolds"; ValueData: """{app}\deskfolds.exe"""; Tasks: startup

[Run]
; Not when Setup was run as administrator: deskfolds would stay elevated, with every program
; it starts, and Explorer could not drop files on it. It then starts from the Start menu, or
; at the next sign-in when it starts with Windows.
Filename: "{app}\deskfolds.exe"; Description: "{cm:LaunchProgram,deskfolds}"; Flags: nowait postinstall skipifsilent; Check: not IsAdmin

[UninstallRun]
Filename: "{app}\deskfolds.exe"; Parameters: "--quit"; Flags: runhidden waituntilterminated; RunOnceId: "Quit"

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  DesktopMenuKey = 'Software\Classes\DesktopBackground\Shell\deskfolds.newfolder';
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{A7AA71BB-FFFA-46A0-87C8-F0584E4A4B9E}_is1';

function Installed(var Version: String): Boolean;
begin
  Result := RegQueryStringValue(HKEY_CURRENT_USER, UninstallKey, 'DisplayVersion', Version);
end;

// When deskfolds is already installed, the first page says so: an update, a reinstall of the
// same version, or a step back to an older one. The startup option then shows what is set now,
// which deskfolds may have changed since.
procedure InitializeWizard;
var
  Version, Title, Subtitle, Text: String;
  InstalledPacked, ThisPacked: Int64;
begin
  if not Installed(Version) then
    exit;
  if not RegValueExists(HKEY_CURRENT_USER, RunKey, 'deskfolds') then
    WizardSelectTasks('!startup');
  Title := CustomMessage('InstalledTitle');
  if Version = '{#AppVersion}' then begin
    Subtitle := CustomMessage('ReinstallSubtitle');
    Text := FmtMessage(CustomMessage('ReinstallText'), [Version]);
  end else if StrToVersion(Version, InstalledPacked) and StrToVersion('{#AppVersion}', ThisPacked)
      and (ComparePackedVersion(InstalledPacked, ThisPacked) > 0) then begin
    Title := CustomMessage('OlderTitle');
    Subtitle := CustomMessage('OlderSubtitle');
    Text := FmtMessage(CustomMessage('OlderText'), [Version, '{#AppVersion}']);
  end else begin
    Subtitle := CustomMessage('UpdateSubtitle');
    Text := FmtMessage(CustomMessage('UpdateText'), [Version, '{#AppVersion}']);
  end;
  CreateOutputMsgPage(wpWelcome, Title, Subtitle, Text);
end;

// The first installation adds the Start menu shortcut; an update keeps the choice made since.
function WantsStartMenu: Boolean;
var
  Version: String;
begin
  Result := not Installed(Version) or FileExists(ExpandConstant('{autoprograms}\deskfolds.lnk'));
end;

// The running deskfolds, installed or not, is closed first: the new one, unpacked in the
// temporary folder, asks it to quit.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  ExtractTemporaryFile('deskfolds.exe');
  Exec(ExpandConstant('{tmp}\deskfolds.exe'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Exe: String;
begin
  if CurStep <> ssPostInstall then
    exit;
  // Unticking the startup option also removes an entry that deskfolds added.
  if not WizardIsTaskSelected('startup') then
    RegDeleteValue(HKEY_CURRENT_USER, RunKey, 'deskfolds');
  // The desktop menu entry, when it is on, now opens this deskfolds.
  if RegKeyExists(HKEY_CURRENT_USER, DesktopMenuKey + '\command') then begin
    Exe := ExpandConstant('{app}\deskfolds.exe');
    RegWriteStringValue(HKEY_CURRENT_USER, DesktopMenuKey, 'Icon', '"' + Exe + '",0');
    RegWriteStringValue(HKEY_CURRENT_USER, DesktopMenuKey + '\command', '', '"' + Exe + '" --new-folder');
  end;
end;

// What deskfolds added to Windows, when it opens this installation. The folders, settings and
// files in %APPDATA%\deskfolds are the user's: they stay.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Exe, Value: String;
begin
  if CurUninstallStep <> usPostUninstall then
    exit;
  Exe := Lowercase(ExpandConstant('{app}\deskfolds.exe'));
  if RegQueryStringValue(HKEY_CURRENT_USER, RunKey, 'deskfolds', Value) and (Pos(Exe, Lowercase(Value)) > 0) then
    RegDeleteValue(HKEY_CURRENT_USER, RunKey, 'deskfolds');
  if RegQueryStringValue(HKEY_CURRENT_USER, DesktopMenuKey + '\command', '', Value) and (Pos(Exe, Lowercase(Value)) > 0) then
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, DesktopMenuKey);
end;
