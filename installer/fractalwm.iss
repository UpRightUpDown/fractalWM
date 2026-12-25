; Builds the installer, for the current user only. fractalWM does not run as administrator, so it
; does not need a folder that only administrators can change.
;
;   cargo build --release --locked
;   iscc installer\fractalwm.iss

#define Exe "..\target\release\fractalwm.exe"
#define Version GetStringFileInfo(Exe, "ProductVersion")

[Setup]
; Never change this. Windows uses it to see that a new version replaces an old one.
AppId={{6B0F7C1E-3D0B-4B52-9C55-2D9E6B0C7A41}
AppName=fractalWM
AppVersion={#Version}
AppVerName=fractalWM {#Version}
AppPublisherURL=https://github.com/UpRightUpDown/fractalWM
VersionInfoVersion={#Version}
DefaultDirName={autopf}\fractalWM
DisableProgramGroupPage=yes
DisableDirPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
; Windows 11
MinVersion=10.0.22000
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\target\installer
OutputBaseFilename=fractalWM-{#Version}-setup
SetupIconFile=icon.ico
UninstallDisplayIcon={app}\fractalwm.exe
WizardStyle=modern dynamic
Compression=lzma2/max
SolidCompression=yes
; Windows' way to close apps ends fractalWM without letting it put the windows back. See AskToQuit.
CloseApplications=no

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\fractalWM"; Filename: "{app}\fractalwm.exe"

[Run]
Filename: "{app}\fractalwm.exe"; Description: "Start fractalWM now. Nothing moves until you dock a window."; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\fractalWM"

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

{ Asks fractalWM to quit the way its own menu does, so that it puts every window back first. }
function AskToQuit: Boolean;
var
  Path: String;
  Owner: HWND;
  Tries: Integer;
begin
  Path := ExpandConstant('{app}\fractalwm.exe');
  Owner := FindWindowByClassName('fractalWM.Owner');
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
  if not AskToQuit then
    Result := 'fractalWM is still running. Right-click its icon by the clock, choose Quit fractalWM, and try again.';
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  { The first step after the user said yes. }
  if (Step = usAppMutexCheck) and not AskToQuit then begin
    SuppressibleMsgBox('fractalWM is still running. Right-click its icon by the clock, choose Quit fractalWM, and try again.', mbError, MB_OK, IDOK);
    Abort;
  end;
  { The menu item "Start when I sign in" writes this. }
  if Step = usPostUninstall then
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'fractalWM');
end;
