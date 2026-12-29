; Builds uiSpot-Setup.exe from the staged folder dist\uiSpot.
; A test build can pass /DName=... so it never touches the real install.
#ifndef Name
  #define Name "uiSpot"
#endif

[Setup]
AppName={#Name}
AppVersion=0.1.0
AppId={#Name}
; Per-user install: no administrator prompt.
PrivilegesRequired=lowest
DefaultDirName={autopf}\{#Name}
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\dist
OutputBaseFilename=uiSpot-Setup
Compression=lzma2
SolidCompression=yes
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\uiSpot.exe

; Drop the old engine libraries so an update leaves no stale files behind.
[InstallDelete]
Type: filesandordirs; Name: "{app}\engine\_internal"

[Files]
Source: "..\dist\uiSpot\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion
Source: "..\vendor\MicrosoftEdgeWebview2Setup.exe"; Flags: dontcopy

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\uiSpot.exe"
Name: "{autodesktop}\{#Name}"; Filename: "{app}\uiSpot.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\uiSpot.exe"; Description: "Open uiSpot"; Flags: nowait postinstall skipifsilent
; The Update button installs silently, then reopens the app.
Filename: "{app}\uiSpot.exe"; Flags: nowait; Check: IsUpdate

[Code]
{ WebView2 draws the window. Microsoft records its version here when installed. }
function HasWebView2: Boolean;
var
  Version: String;
  Key: String;
begin
  Key := 'Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';
  Result := (RegQueryStringValue(HKLM, 'SOFTWARE\WOW6432Node\' + Key, 'pv', Version) or
    RegQueryStringValue(HKCU, 'Software\' + Key, 'pv', Version)) and (Version <> '') and (Version <> '0.0.0.0');
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Result := '';
  if HasWebView2 then exit;
  ExtractTemporaryFile('MicrosoftEdgeWebview2Setup.exe');
  Exec(ExpandConstant('{tmp}\MicrosoftEdgeWebview2Setup.exe'), '/silent /install', '', SW_HIDE, ewWaitUntilTerminated, Code);
  if not HasWebView2 then
    Result := 'uiSpot needs Microsoft WebView2, which could not be installed. Check your connection and try again.';
end;

function IsUpdate: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;
