; Per-user installer (no administrator rights). package.ps1 passes Version, StageDir, OutputDir and OutputName.
; The save file in %APPDATA%\xmas-tree is never touched.

[Setup]
AppId={{6F1B0E57-9D0C-4C7A-9B8E-3A4D2C51E7F2}
AppName=Xmas Tree
AppVersion={#Version}
AppPublisher=xmas-tree
AppPublisherURL=https://github.com/d0br1n/christmas-tree
VersionInfoVersion={#Version}
PrivilegesRequired=lowest
DefaultDirName={autopf}\xmas-tree
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir={#OutputDir}
OutputBaseFilename={#OutputName}
SetupIconFile={#StageDir}\xmas-tree.ico
UninstallDisplayIcon={app}\xmas-tree.ico
Compression=lzma2/max
SolidCompression=yes
; the running copy is stopped by path in [Code], for upgrades and uninstalls alike
CloseApplications=no
; an upgrade must not tick "start at login" again for someone who has since switched it off
UsePreviousTasks=no

[Tasks]
Name: startup; Description: "Start Xmas Tree when I sign in"; Flags: unchecked

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Xmas Tree"; Filename: "{app}\xmas-tree.exe"; IconFilename: "{app}\xmas-tree.ico"

[Registry]
; the same entry the app's "Start at login" writes; a "disabled" mark left by Task Manager would keep it off
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "xmas-tree"; \
    ValueData: """{app}\xmas-tree.exe"""; Tasks: startup
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"; ValueType: none; \
    ValueName: "xmas-tree"; Flags: deletevalue; Tasks: startup

[UninstallDelete]
; the copies of its fonts the app writes for itself (the save file, under %APPDATA%, stays)
Type: filesandordirs; Name: "{localappdata}\xmas-tree\fonts"
Type: dirifempty; Name: "{localappdata}\xmas-tree"

[Run]
Filename: "{app}\xmas-tree.exe"; Description: "Start Xmas Tree"; Flags: nowait postinstall skipifsilent

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  ApprovedKey = 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run';

function UnderApp(Path: String): Boolean;
begin
  Result := Pos(Lowercase(AddBackslash(ExpandConstant('{app}'))), Lowercase(Path)) = 1;
end;

{ The running copies of the installed program: by full path, so nothing else is ever ended. }
function AppProcesses(var Ids: TArrayOfInteger): Integer;
var
  Locator, Service, Found, Process: Variant;
  I: Integer;
begin
  Result := 0;
  Locator := CreateOleObject('WbemScripting.SWbemLocator');
  Service := Locator.ConnectServer('.', 'root\CIMV2');
  Found := Service.ExecQuery('SELECT ProcessId, ExecutablePath FROM Win32_Process');
  for I := 0 to Found.Count - 1 do
  begin
    Process := Found.ItemIndex(I);
    if not VarIsNull(Process.ExecutablePath) then
      if (CompareText(Process.ExecutablePath, ExpandConstant('{app}\xmas-tree.exe')) = 0) and (Result < GetArrayLength(Ids)) then
      begin
        Ids[Result] := Process.ProcessId;
        Result := Result + 1;
      end;
  end;
end;

{ Ask the running copy to close (it saves on the way out), then end it if it has not within 5 seconds. }
function StopApp: Boolean;
var
  Ids: TArrayOfInteger;
  Count, I, Tries, Code: Integer;
begin
  Result := True;
  try
    SetArrayLength(Ids, 64);
    Count := AppProcesses(Ids);
    if Count = 0 then
      exit;
    for I := 0 to Count - 1 do
      Exec(ExpandConstant('{sys}\taskkill.exe'), '/PID ' + IntToStr(Ids[I]), '', SW_HIDE, ewWaitUntilTerminated, Code);
    for Tries := 1 to 20 do
    begin
      Sleep(250);
      Count := AppProcesses(Ids);
      if Count = 0 then
        exit;
    end;
    for I := 0 to Count - 1 do
      Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /PID ' + IntToStr(Ids[I]), '', SW_HIDE, ewWaitUntilTerminated, Code);
    for Tries := 1 to 20 do
    begin
      Sleep(250);
      if AppProcesses(Ids) = 0 then
        exit;
    end;
    Result := False;
  except
    Log('Could not stop the running copy: ' + GetExceptionMessage);
    Result := False;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not StopApp then
    Result := 'Xmas Tree is still running. Close it (right-click the tree, Quit) and try again.';
end;

{ The Run value goes only if it starts this installation's program: a portable copy's stays. }
procedure RemoveRunValue;
var
  Value: String;
begin
  if RegQueryStringValue(HKCU, RunKey, 'xmas-tree', Value) then
  begin
    StringChangeEx(Value, '"', '', True);
    if UnderApp(Value) then
    begin
      RegDeleteValue(HKCU, RunKey, 'xmas-tree');
      RegDeleteValue(HKCU, ApprovedKey, 'xmas-tree');
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    StopApp;
    RemoveRunValue;
  end;
end;
