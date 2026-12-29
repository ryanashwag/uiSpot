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
function IsUpdate: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;
