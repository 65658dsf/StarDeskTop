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
Name: "desktop"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Stage}\StarDesk.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\StarDeskEngine.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\*.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\*.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\Wallpapers\Default\*"; DestDir: "{app}\Wallpapers\Default"; Flags: recursesubdirs onlyifdoesntexist; Check: FreshInstall

[Icons]
Name: "{autoprograms}\StarDesk"; Filename: "{app}\StarDesk.exe"
Name: "{autodesktop}\StarDesk"; Filename: "{app}\StarDesk.exe"; Tasks: desktop

[Run]
Filename: "{app}\StarDesk.exe"; Description: "{cm:LaunchProgram,StarDesk}"; Flags: nowait postinstall skipifsilent

[Code]
var
  FirstInstall: Boolean;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  FirstInstall := not FileExists(ExpandConstant('{app}\StarDesk.exe'));
  Result := '';
end;

function FreshInstall: Boolean;
begin
  Result := FirstInstall;
end;
