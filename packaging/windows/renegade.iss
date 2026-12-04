; Renegade's installer (docs/specs/updater.md): per user, no administrator rights, the install
; layout the updater keeps. Renegade's own installer window (crates/renegade-installer, D170)
; carries this setup and runs it with /VERYSILENT; its wizard shows only where WebView2 is
; missing. Compiled by scripts/package.ps1 with Inno Setup 6:
;   ISCC /DVersion=x.y.z /DSource=<layout> /DOutput=<dir> packaging\windows\renegade.iss
; <layout> holds the launcher as renegade.exe and the version in versions\<version>\.

#ifndef Version
  #error Pass /DVersion=x.y.z
#endif

[Setup]
AppId=Renegade
AppName=Renegade
AppVersion={#Version}
AppPublisher=Çağlayan Karagözler
PrivilegesRequired=lowest
DefaultDirName={autopf}\Renegade
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#Output}
OutputBaseFilename=renegade-{#Version}-windows-x64-setup
Compression=lzma2/max
SolidCompression=yes
; Dark like Renegade (D170): the uninstaller, and the wizard where WebView2 is missing.
WizardStyle=modern dark
; Renegade's icon (D124): made from ui/logo.svg by scripts/icon.py.
SetupIconFile=renegade.ico
UninstallDisplayIcon={app}\renegade.exe
; Tells Windows its app associations changed, so Settings › Default apps lists Renegade at once (D166).
ChangesAssociations=yes

[Messages]
UninstalledAll=Renegade is removed. Your profile stays on this computer, in case you come back.

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#Source}\renegade.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Source}\versions\{#Version}\*"; DestDir: "{app}\versions\{#Version}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\Renegade"; Filename: "{app}\renegade.exe"
Name: "{autodesktop}\Renegade"; Filename: "{app}\renegade.exe"; Tasks: desktopicon

; Renegade as a browser Windows knows (D166), for this user: listed in Settings › Default apps,
; and the ProgIDs its links and files open with. The command passes the link after `--`, so
; nothing in it reads as a switch; the app checks it (http, https, file and paths only).
; Every key goes on uninstall. The portable zip registers nothing.
[Registry]
Root: HKCU; Subkey: "Software\Classes\RenegadeHTML"; ValueType: string; ValueName: ""; ValueData: "Renegade HTML Document"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\RenegadeHTML"; ValueType: string; ValueName: "AppUserModelId"; ValueData: "Renegade"
Root: HKCU; Subkey: "Software\Classes\RenegadeHTML\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\renegade.exe,0"
Root: HKCU; Subkey: "Software\Classes\RenegadeHTML\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\renegade.exe"" -- ""%1"""
Root: HKCU; Subkey: "Software\Classes\RenegadeURL"; ValueType: string; ValueName: ""; ValueData: "Renegade URL"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\RenegadeURL"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\RenegadeURL\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\renegade.exe,0"
Root: HKCU; Subkey: "Software\Classes\RenegadeURL\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\renegade.exe"" -- ""%1"""
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade"; ValueType: string; ValueName: ""; ValueData: "Renegade"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\renegade.exe,0"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\renegade.exe"""
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Renegade"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "A web browser without ads, trackers or cookie banners."
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\renegade.exe,0"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\Capabilities\StartMenu"; ValueType: string; ValueName: "StartMenuInternet"; ValueData: "Renegade"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\Capabilities\URLAssociations"; ValueType: string; ValueName: "http"; ValueData: "RenegadeURL"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\Capabilities\URLAssociations"; ValueType: string; ValueName: "https"; ValueData: "RenegadeURL"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\Capabilities\FileAssociations"; ValueType: string; ValueName: ".htm"; ValueData: "RenegadeHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\Capabilities\FileAssociations"; ValueType: string; ValueName: ".html"; ValueData: "RenegadeHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\Capabilities\FileAssociations"; ValueType: string; ValueName: ".shtml"; ValueData: "RenegadeHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\Capabilities\FileAssociations"; ValueType: string; ValueName: ".xht"; ValueData: "RenegadeHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\Capabilities\FileAssociations"; ValueType: string; ValueName: ".xhtml"; ValueData: "RenegadeHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pdf"; ValueData: "RenegadeHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\Capabilities\FileAssociations"; ValueType: string; ValueName: ".svg"; ValueData: "RenegadeHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Renegade\Capabilities\FileAssociations"; ValueType: string; ValueName: ".webp"; ValueData: "RenegadeHTML"
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Renegade"; ValueData: "Software\Clients\StartMenuInternet\Renegade\Capabilities"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\renegade.exe"; Description: "{cm:LaunchProgram,Renegade}"; Flags: nowait postinstall skipifsilent

; What the updater added after the install. The profile (%LOCALAPPDATA%\Renegade) stays.
[UninstallDelete]
Type: filesandordirs; Name: "{app}\versions"
Type: filesandordirs; Name: "{app}\staging"
Type: files; Name: "{app}\current.json"
Type: files; Name: "{app}\current.json.tmp"
Type: files; Name: "{app}\launcher.log"

[Code]
// The version current.json names before this install, if any: kept as "previous", so the
// launcher can roll back to it (the updater's own clean-up deletes older versions).
function Installed(): String;
var
  Text: AnsiString;
  I: Integer;
begin
  Result := '';
  if LoadStringFromFile(ExpandConstant('{app}\current.json'), Text) then
  begin
    I := Pos('"version":"', Text);
    if I > 0 then
    begin
      Result := Copy(Text, I + 11, MaxInt);
      Result := Copy(Result, 1, Pos('"', Result) - 1);
    end;
  end;
end;

// Chromium starts some services in an AppContainer (WebXR's device service, the on-device
// model), and those start only if the AppContainer may read the program. Grant what Chrome's
// installer grants, inherited by every file the updater adds later: read and execute for the
// chromeInstallFiles and lpacChromeInstallFiles capabilities (S6, as scripts\build-sandboxed.ps1).
procedure GrantSandbox();
var
  Code: Integer;
begin
  if not Exec(ExpandConstant('{sys}\icacls.exe'),
    '"' + ExpandConstant('{app}') + '" /grant:r'
    + ' *S-1-15-3-1024-3424233489-972189580-2057154623-747635277-1604371224-316187997-3786583170-1043257646:(OI)(CI)(RX)'
    + ' *S-1-15-3-1024-2302894289-466761758-1166120688-1039016420-2430351297-4240214049-4028510897-3317428798:(OI)(CI)(RX)',
    '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
    Log('icacls failed: immersive WebXR will not work');
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Old, Text: String;
begin
  if CurStep = ssPostInstall then
  begin
    GrantSandbox();
    Old := Installed();
    Text := '{"version":"{#Version}"';
    if (Old <> '') and (Old <> '{#Version}') then
      Text := Text + ',"previous":"' + Old + '"';
    if not SaveStringToFile(ExpandConstant('{app}\current.json'), Text + '}', False) then
      RaiseException('Cannot write current.json');
  end;
end;
