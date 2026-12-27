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
Uninstallable=not PortableUpdate
CreateUninstallRegKey=not PortableUpdate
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
Source: "{#Stage}\*.md"; DestDir: "{app}"; Flags: ignoreversion; Check: not PortableUpdate
Source: "{#Stage}\*.txt"; DestDir: "{app}"; Flags: ignoreversion; Check: not PortableUpdate

[Icons]
Name: "{autoprograms}\StarDesk"; Filename: "{app}\StarDesk.exe"; Check: not PortableUpdate
Name: "{autodesktop}\StarDesk"; Filename: "{app}\StarDesk.exe"; Tasks: desktop; Check: not PortableUpdate

[Run]
Filename: "{app}\StarDesk.exe"; Parameters: "--install-wallpapers"; StatusMsg: "正在下载默认壁纸，请稍候…"; Flags: runhidden waituntilterminated; Tasks: wallpapers; Check: FreshInstall
Filename: "{app}\StarDesk.exe"; Description: "{cm:LaunchProgram,StarDesk}"; Flags: nowait postinstall skipifsilent; Check: not PortableUpdate

[Code]
var
  FirstInstall: Boolean;

function PortableUpdate: Boolean;
begin
  Result := ExpandConstant('{param:STARDESKPORTABLE|0}') = '1';
end;

function OfferWallpapers: Boolean;
begin
  Result := not PortableUpdate and not FileExists(ExpandConstant('{app}\StarDesk.exe')) and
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
  if (CurStep = ssPostInstall) and (not PortableUpdate) and
     ((not FirstInstall) or (not WizardIsTaskSelected('wallpapers'))) then begin
    Folder := ExpandConstant('{app}\Wallpapers');
    if ForceDirectories(Folder) and not FileExists(Folder + '\.defaults-initialized') then
      SaveStringToFile(Folder + '\.defaults-initialized', '', False);
  end;
end;
