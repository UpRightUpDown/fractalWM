; Builds the installer, for the current user only. fractalWM does not run as administrator, so it
; does not need a folder that only administrators can change. It asks nothing: opening it installs
; fractalWM and starts it.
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
AppPublisher=UpRightUpDown
AppComments=A window manager for Windows
AppSupportURL=https://github.com/UpRightUpDown/fractalWM/issues
AppPublisherURL=https://github.com/UpRightUpDown/fractalWM
VersionInfoVersion={#Version}
DefaultDirName={autopf}\fractalWM
DisableProgramGroupPage=yes
DisableDirPage=yes
DisableReadyPage=yes
DisableFinishedPage=yes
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
; It does nothing here. The menu item "Dock administrator windows" lets it copy itself to the folder
; for programs, and asks for permission then.
Source: "..\target\release\fractalwm-helper.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "icon.png"; Flags: dontcopy

[Icons]
Name: "{autoprograms}\fractalWM"; Filename: "{app}\fractalwm.exe"

[Run]
Filename: "{app}\fractalwm.exe"; Flags: nowait skipifsilent
; An update that a program does in the background leaves it as it was.
Filename: "{app}\fractalwm.exe"; Flags: nowait skipifnotsilent; Check: WasRunning

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\fractalWM"

[Code]
const
  WM_CLOSE = $0010;
  WaitSeconds = 15;
  BM_CLICK = $00F5;
  StillRunning = 'fractalWM is still running. Right-click its icon by the clock, choose Quit fractalWM, and try again.';

var
  HasQuit: Boolean;

function WasRunning: Boolean;
begin
  Result := HasQuit;
end;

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
  if Owner <> 0 then begin
    HasQuit := True;
    PostMessage(Owner, WM_CLOSE, 0, 0);
  end;
  Tries := WaitSeconds * 10;
  while IsInUse(Path) and (Tries > 0) do begin
    Sleep(100);
    Tries := Tries - 1;
  end;
  Result := not IsInUse(Path);
end;

{ The wizard becomes one small window with what happens and how far that is. }
procedure InitializeWizard;
var
  Icon: TBitmapImage;
  What: TNewStaticText;
  Edge, Left: Integer;
begin
  ExtractTemporaryFile('icon.png');
  Edge := ScaleX(24);
  Left := Edge + ScaleX(48) + ScaleX(16);
  WizardForm.OuterNotebook.Hide;
  WizardForm.Bevel.Hide;
  WizardForm.ClientWidth := ScaleX(400);
  WizardForm.ClientHeight := ScaleY(96);
  WizardForm.Position := poScreenCenter;

  Icon := TBitmapImage.Create(WizardForm);
  Icon.Parent := WizardForm;
  Icon.PngImage.LoadFromFile(ExpandConstant('{tmp}\icon.png'));
  Icon.Stretch := True;
  Icon.SetBounds(Edge, ScaleY(24), ScaleX(48), ScaleY(48));

  What := TNewStaticText.Create(WizardForm);
  What.Parent := WizardForm;
  What.Caption := 'Installing fractalWM...';
  What.Font.Size := 11;
  What.Left := Left;
  What.Top := ScaleY(26);

  WizardForm.ProgressGauge.Parent := WizardForm;
  WizardForm.ProgressGauge.SetBounds(Left, ScaleY(60), WizardForm.ClientWidth - Left - Edge, ScaleY(6));
end;

{ Inno Setup always shows a page before it starts, also when all are turned off. }
procedure CurPageChanged(Page: Integer);
begin
  WizardForm.BackButton.Left := -WizardForm.Width;
  WizardForm.NextButton.Left := -WizardForm.Width;
  WizardForm.CancelButton.Left := -WizardForm.Width;
  if Page = wpReady then
    PostMessage(WizardForm.NextButton.Handle, BM_CLICK, 0, 0);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  while not AskToQuit do
    if SuppressibleMsgBox(StillRunning, mbError, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY then begin
      Result := StillRunning;
      { There is no page to show that on. }
      if not WizardSilent then
        PostMessage(WizardForm.Handle, WM_CLOSE, 0, 0);
      exit;
    end;
end;

{ Closing the small window stops it without another question. }
procedure CancelButtonClick(Page: Integer; var Cancel, Confirm: Boolean);
begin
  Confirm := False;
end;

{ The helper for administrator windows is in a folder of its own, and Windows asks for permission to
  take it away. }
procedure RemoveHelper;
var
  Helper: String;
  Code: Integer;
begin
  Helper := ExpandConstant('{app}\fractalwm-helper.exe');
  if not Exec(Helper, '--is-installed', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
    exit;
  if not ShellExec('runas', Helper, '--remove', '', SW_HIDE, ewWaitUntilTerminated, Code)
      or (Code <> 0) then
    SuppressibleMsgBox('The helper for administrator windows is still in ' +
      ExpandConstant('{commonpf}\fractalWM') + '. An administrator can delete that folder.',
      mbInformation, MB_OK, IDOK);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  { The first step after the user said yes. }
  if (Step = usAppMutexCheck) and not AskToQuit then begin
    SuppressibleMsgBox(StillRunning, mbError, MB_OK, IDOK);
    Abort;
  end;
  if Step = usUninstall then
    RemoveHelper;
  { The menu item "Start when I sign in" writes this. }
  if Step = usPostUninstall then
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'fractalWM');
end;
