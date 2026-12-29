; Builds uiSpot-Setup.exe from the staged folder dist\uiSpot.
; A test build can pass /DName=... so it never touches the real install.
#ifndef Name
  #define Name "uiSpot"
#endif
; The number uiSpot.exe was compiled with; scripts\build.ps1 passes both.
#ifndef Build
  #error Pass /DBuild=number, the UISPOT_BUILD that uiSpot.exe was compiled with
#endif
; As src/main.rs looks for it.
#define Engine "engine-" + Build
; Marks an engine folder as made by Setup, and so safe to replace or remove.
#define Marker "uispot-engine.txt"
; Where Inno records an install, and where this script records its own.
#define Uninstall "Software\Microsoft\Windows\CurrentVersion\Uninstall\" + Name + "_is1"
#define Record "Software\" + Name
#define AppSum GetSHA256OfFile(AddBackslash(SourcePath) + "..\dist\uiSpot\uiSpot.exe")

[Setup]
AppName={#Name}
AppVersion=0.4.0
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

; Each build's engine has its own folder, so an update never writes into the one
; in use. Setup installs in this order.
[Files]
Source: "{#Marker}"; DestDir: "{app}\{#Engine}"; Flags: ignoreversion
Source: "..\dist\uiSpot\engine\*"; DestDir: "{app}\{#Engine}"; Flags: recursesubdirs ignoreversion
Source: "..\dist\uiSpot\*"; DestDir: "{app}"; Excludes: "\engine,\uiSpot.exe"; Flags: recursesubdirs ignoreversion
; Last: replacing this file is what switches to the new engine. Stopped before
; that, the old app and its engine are as they were.
Source: "..\dist\uiSpot\uiSpot.exe"; DestDir: "{app}"; Flags: ignoreversion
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

; The engine's caches, by the names engine\spotify_speed.py and engine.py use.
; Anything else in that folder stays.
[UninstallDelete]
Type: files; Name: "{localappdata}\{#Name}\spotify-hashes.json"
Type: files; Name: "{localappdata}\{#Name}\spotify-hashes.json.*.part"
Type: files; Name: "{localappdata}\{#Name}\spotify-session.json"
Type: files; Name: "{localappdata}\{#Name}\spotify-session.json.*.part"
Type: files; Name: "{localappdata}\{#Name}\youtube.json"
Type: dirifempty; Name: "{localappdata}\{#Name}"
#if Name == "uiSpot"
; What WebView2 keeps for the app, in the one folder it makes itself. The name
; before it is the identifier in tauri.conf.json.
Type: filesandordirs; Name: "{localappdata}\io.github.ryanashwag.uispot\EBWebView"
Type: dirifempty; Name: "{localappdata}\io.github.ryanashwag.uispot"
#endif

[Code]
var
  // The app being updated is version 0.1.0, with its engine in engine\.
  Legacy: Boolean;

// WebView2 draws the window. Microsoft records its version here when installed.
function HasWebView2: Boolean;
var
  Version: String;
  Key: String;
begin
  Key := 'Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';
  Result := (RegQueryStringValue(HKLM, 'SOFTWARE\WOW6432Node\' + Key, 'pv', Version) or
    RegQueryStringValue(HKCU, 'Software\' + Key, 'pv', Version)) and (Version <> '') and (Version <> '0.0.0.0');
end;

function IsUpdate: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

// True only if the chosen folder is where this app is already installed.
function IsPreviousInstall: Boolean;
var
  Folder: String;
begin
  Result := RegQueryStringValue(HKA, '{#Uninstall}', 'Inno Setup: App Path', Folder)
    and (CompareText(AddBackslash(Folder), AddBackslash(ExpandConstant('{app}'))) = 0);
end;

// True only for an install of 0.1.0 that has not been moved to an engine folder
// per build. Only then is engine\ known to be the app's own. LegacyEngine is what
// a move that could not be finished leaves, once the version is a newer one.
function IsLegacyInstall: Boolean;
var
  Version: String;
begin
  Result := IsPreviousInstall
    and not RegValueExists(HKA, '{#Record}', 'EnginePerBuild')
    and (RegValueExists(HKA, '{#Record}', 'LegacyEngine')
      or (RegQueryStringValue(HKA, '{#Uninstall}', 'DisplayVersion', Version)
        and (Version = '0.1.0')));
end;

// From here on, updates leave engine\ alone.
procedure RecordEnginePerBuild;
begin
  if not RegWriteDWordValue(HKA, '{#Record}', 'EnginePerBuild', 1) then
    Log('Could not record the engine layout')
  else
    RegDeleteValue(HKA, '{#Record}', 'LegacyEngine');
end;

// Returns why the app could not work here, or nothing.
function AddWebView2: String;
var
  Code: Integer;
begin
  Result := '';
  if HasWebView2 then
    exit;
  ExtractTemporaryFile('MicrosoftEdgeWebview2Setup.exe');
  Exec(ExpandConstant('{tmp}\MicrosoftEdgeWebview2Setup.exe'), '/silent /install', '',
    SW_HIDE, ewWaitUntilTerminated, Code);
  if not HasWebView2 then
    Result := '{#Name} needs Microsoft WebView2, which could not be installed. ' +
      'Check your connection and try again.';
end;

// Runs before anything is changed. A returned message stops the install.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Folder: String;
begin
  Result := '';
  Folder := ExpandConstant('{app}\{#Engine}');
  if FileExists(Folder) or (DirExists(Folder) and not FileExists(Folder + '\{#Marker}')) then
    Result := Folder + ' already exists and was not made by {#Name}. ' +
      'Move it elsewhere, or install to another folder.';
  if Result = '' then
    Result := AddWebView2;
  Legacy := IsLegacyInstall;
  // Recorded now where there is nothing to move, so that no later stop can lose it.
  if (Result = '') and not Legacy then
    RecordEnginePerBuild;
  // The version that tells is about to change, so note it for a later try.
  if (Result = '') and Legacy then
    RegWriteDWordValue(HKA, '{#Record}', 'LegacyEngine', 1);
end;

// Removes the engine in a folder, and the folder if nothing else is in it. The
// marker goes last, so that what could not be removed now is tried again.
procedure RemoveEngine(Folder, Marker: String);
begin
  if DirExists(Folder + '\_internal') and not DelTree(Folder + '\_internal', True, True, True) then
    Log('Could not remove ' + Folder + '\_internal');
  if FileExists(Folder + '\engine.exe') and not DeleteFile(Folder + '\engine.exe') then
    Log('Could not remove ' + Folder + '\engine.exe');
  if not DirExists(Folder + '\_internal') and not FileExists(Folder + '\engine.exe') then
  begin
    if Marker <> '' then
      DeleteFile(Folder + '\' + Marker);
    if not RemoveDir(Folder) then
      Log('Kept ' + Folder);
  end;
end;

// Removes the engine folders Setup made, except the one named `Keep`.
procedure RemoveEngines(Keep: String);
var
  Found: TFindRec;
  Folder: String;
begin
  if not FindFirst(ExpandConstant('{app}\engine-*'), Found) then
    exit;
  try
    repeat
      Folder := ExpandConstant('{app}\') + Found.Name;
      if (Found.Attributes and FILE_ATTRIBUTE_DIRECTORY <> 0)
        and (CompareText(Found.Name, Keep) <> 0)
        and FileExists(Folder + '\{#Marker}') then
        RemoveEngine(Folder, '{#Marker}');
    until not FindNext(Found);
  finally
    FindClose(Found);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  App: String;
begin
  if CurStep <> ssPostInstall then
    exit;
  // Old engines go only once the new app is certainly in place: a file that was
  // skipped would leave the old app, which needs its own.
  App := ExpandConstant('{app}\uiSpot.exe');
  if not FileExists(App) or (CompareText(GetSHA256OfFile(App), '{#AppSum}') <> 0) then
    exit;
  RemoveEngines('{#Engine}');
  if Legacy then
  begin
    RemoveEngine(ExpandConstant('{app}\engine'), '');
    // Left unrecorded while any of it remains, so that the next update retries.
    if FileExists(ExpandConstant('{app}\engine\engine.exe'))
      or DirExists(ExpandConstant('{app}\engine\_internal')) then
      exit;
    RecordEnginePerBuild;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  // Includes what an interrupted update left, which no uninstall log lists.
  if CurUninstallStep = usUninstall then
    RemoveEngines('');
  if CurUninstallStep = usPostUninstall then
  begin
    RegDeleteValue(HKA, '{#Record}', 'EnginePerBuild');
    RegDeleteValue(HKA, '{#Record}', 'LegacyEngine');
    RegDeleteKeyIfEmpty(HKA, '{#Record}');
    // What src\notify.rs writes so that Windows can name the notification, and
    // what Windows then keeps about it. A test build leaves the real ones alone.
#if Name == "uiSpot"
    RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\AppUserModelId\uiSpot.App');
    RegDeleteKeyIncludingSubkeys(HKCU,
      'Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\uiSpot.App');
#endif
  end;
end;

// Uninstalling while the app is open would leave its files behind. The app holds
// this mutex; see src/main.rs. Upgrades need no check: Setup closes open files.
function InitializeUninstall: Boolean;
begin
  Result := True;
  while Result and CheckForMutexes('{#Name}-running') do
    Result := SuppressibleMsgBox('Close {#Name}, then choose OK to continue.',
      mbError, MB_OKCANCEL, IDCANCEL) = IDOK;
end;
