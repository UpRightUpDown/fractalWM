; Builds the installer, for the current user only. FractalWM does not run as administrator, so it
; does not need a folder that only administrators can change.
;
;   cargo build --release --locked
;   iscc installer\fractalwm.iss

#define Exe "..\target\release\fractalwm.exe"
#define Version GetStringFileInfo(Exe, "ProductVersion")

[Setup]
; Never change this. Windows uses it to see that a new version replaces an old one.
AppId={{6B0F7C1E-3D0B-4B52-9C55-2D9E6B0C7A41}
AppName=FractalWM
AppVersion={#Version}
AppVerName=FractalWM {#Version}
AppPublisherURL=https://github.com/UpRightUpDown/fractalWM
VersionInfoVersion={#Version}
DefaultDirName={autopf}\FractalWM
DisableProgramGroupPage=yes
DisableDirPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
; Windows 11
MinVersion=10.0.22000
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\target\installer
OutputBaseFilename=FractalWM-{#Version}-setup
SetupIconFile=icon.ico
UninstallDisplayIcon={app}\fractalwm.exe
WizardStyle=modern dynamic
Compression=lzma2/max
SolidCompression=yes
; Windows' way to close apps ends FractalWM without letting it put the windows back. See QuitFractalWM.
CloseApplications=no

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\FractalWM"; Filename: "{app}\fractalwm.exe"

[Run]
Filename: "{app}\fractalwm.exe"; Description: "Start FractalWM now. Nothing moves until you dock a window."; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\FractalWM"

[Code]
const
  WM_CLOSE = $0010;
  WaitSeconds = 15;

{ The safety copy runs from the same file and ends after the program does. }
function IsInUse(Path: String): Boolean;
var
  Stream: TFileStream;
begin
  Result := False;
  if not FileExists(Path) then
    exit;
  try
    Stream := TFileStream.Create(Path, fmOpenReadWrite or fmShareExclusive);
    Stream.Free;
  except
    Result := True;
  end;
end;

{ Asks FractalWM to quit the way its own menu does, so that it puts every window back first. }
function QuitFractalWM: Boolean;
var
  Path: String;
  Owner: HWND;
  Tries: Integer;
begin
  Path := ExpandConstant('{app}\fractalwm.exe');
  Owner := FindWindowByClassName('FractalWM.Owner');
  if Owner <> 0 then
    PostMessage(Owner, WM_CLOSE, 0, 0);
  Tries := WaitSeconds * 10;
  while IsInUse(Path) and (Tries > 0) do begin
    Sleep(100);
    Tries := Tries - 1;
  end;
  Result := not IsInUse(Path);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not QuitFractalWM then
    Result := 'FractalWM is still running. Right-click its icon by the clock, choose Quit FractalWM, and try again.';
end;

function InitializeUninstall: Boolean;
begin
  Result := QuitFractalWM;
  if not Result then
    SuppressibleMsgBox('FractalWM is still running. Right-click its icon by the clock, choose Quit FractalWM, and try again.', mbError, MB_OK, IDOK);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  { The menu item "Start when I sign in" writes this. }
  if Step = usPostUninstall then
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'FractalWM');
end;
