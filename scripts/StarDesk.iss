[Setup]
AppId=cn.xzncraft.StarDesk
AppName=StarDesk
AppVersion={#Version}
AppPublisher=NingMeng123
AppPublisherURL=https://github.com/65658dsf/StarDeskTop
AppUpdatesURL=https://github.com/65658dsf/StarDeskTop/releases
DefaultDirName={localappdata}\Programs\StarDesk
DefaultGroupName=StarDesk
UsePreviousAppDir=yes
UsePreviousTasks=yes
DisableDirPage=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DisableProgramGroupPage=yes
WizardStyle=modern
UninstallDisplayIcon={app}\StarDesk.exe
SetupIconFile=..\ui\app.ico
Compression=lzma2/fast
SolidCompression=yes
CloseApplications=yes
RestartApplications=no
VersionInfoVersion={#Version}.0

[Tasks]
Name: "wallpapers"; Description: "下载默认壁纸（约 48 MB）"; GroupDescription: "StarDesk"; Check: OfferWallpapers
Name: "desktop"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Stage}\StarDesk.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\StarDeskEngine.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\*.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\*.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\StarDesk"; Filename: "{app}\StarDesk.exe"
Name: "{autodesktop}\StarDesk"; Filename: "{app}\StarDesk.exe"; Tasks: desktop

[Run]
Filename: "{app}\StarDesk.exe"; Parameters: "--install-wallpapers"; StatusMsg: "正在下载默认壁纸，请稍候…"; Flags: runhidden waituntilterminated; Tasks: wallpapers; Check: FreshInstall
Filename: "{app}\StarDesk.exe"; Description: "{cm:LaunchProgram,StarDesk}"; Flags: nowait postinstall skipifsilent

[Code]
var
  FirstInstall: Boolean;

function OfferWallpapers: Boolean;
begin
  Result := not FileExists(ExpandConstant('{app}\StarDesk.exe')) and
    not DirExists(ExpandConstant('{app}\Wallpapers\Default')) and
    not FileExists(ExpandConstant('{app}\Wallpapers\.defaults-initialized'));
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  FirstInstall := OfferWallpapers;
  Result := '';
end;

function FreshInstall: Boolean;
begin
  Result := FirstInstall;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Folder: String;
begin
  if (CurStep = ssPostInstall) and
     ((not FirstInstall) or (not WizardIsTaskSelected('wallpapers'))) then begin
    Folder := ExpandConstant('{app}\Wallpapers');
    if ForceDirectories(Folder) and not FileExists(Folder + '\.defaults-initialized') then
      SaveStringToFile(Folder + '\.defaults-initialized', '', False);
  end;
end;
