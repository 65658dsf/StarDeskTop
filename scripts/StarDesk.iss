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
; Follow the current Windows display language even after an English-only install.
UsePreviousLanguage=no
LanguageDetectionMethod=uilanguage
ShowLanguageDialog=no
Uninstallable=not PortableUpdate
CreateUninstallRegKey=not PortableUpdate
DisableDirPage=no
PrivilegesRequired=lowest
#ifdef X86Build
ArchitecturesAllowed=x86compatible
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
DisableProgramGroupPage=yes
WizardStyle=modern
UninstallDisplayIcon={app}\StarDesk.exe
SetupIconFile=..\ui\app.ico
Compression=lzma2/fast
SolidCompression=yes
CloseApplications=yes
RestartApplications=no
VersionInfoVersion={#Version}.0

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "zh_CN"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
Name: "zh_TW"; MessagesFile: "compiler:Languages\ChineseTraditional.isl"

[CustomMessages]
en.DownloadWallpapers=Download default wallpapers (about 48 MB)
zh_CN.DownloadWallpapers=下载默认壁纸（约 48 MB）
zh_TW.DownloadWallpapers=下載預設桌布（約 48 MB）
en.DownloadingWallpapers=Downloading default wallpapers…
zh_CN.DownloadingWallpapers=正在下载默认壁纸，请稍候…
zh_TW.DownloadingWallpapers=正在下載預設桌布，請稍候…

[Tasks]
Name: "wallpapers"; Description: "{cm:DownloadWallpapers}"; GroupDescription: "StarDesk"; Check: OfferWallpapers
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
Filename: "{app}\StarDesk.exe"; Parameters: "--install-wallpapers"; StatusMsg: "{cm:DownloadingWallpapers}"; Flags: runhidden waituntilterminated; Tasks: wallpapers; Check: FreshInstall
Filename: "{app}\StarDesk.exe"; Description: "{cm:LaunchProgram,StarDesk}"; Flags: nowait postinstall skipifsilent; Check: not PortableUpdate

[Code]
var
  FirstInstall: Boolean;

function PortableUpdate: Boolean;
begin
  Result := ExpandConstant('{param:STARDESKPORTABLE|0}') = '1';
end;

function HasWallpaperLibrary: Boolean;
var
  Folder, Name, Ext: String;
  Entry: TFindRec;
begin
  Folder := ExpandConstant('{app}\Wallpapers');
  Result := FileExists(Folder + '\.defaults-initialized');
  if Result then Exit;
  if FindFirst(Folder + '\*', Entry) then begin
    try
      repeat
        Name := Lowercase(Entry.Name);
        Ext := Lowercase(ExtractFileExt(Name));
        if (Name <> '.') and (Name <> '..') and
           (((Entry.Attributes and FILE_ATTRIBUTE_DIRECTORY) <> 0) or
            (Name = 'project.json') or
            ((Ext <> '') and (Pos('|' + Ext + '|',
              '|.png|.jpg|.jpeg|.gif|.bmp|.webp|.avif|.heic|.tif|.tiff|' +
              '.mp4|.webm|.mov|.m4v|.ogv|.mpkg|.mkv|.avi|.pkg|.html|.htm|') > 0))) then begin
          Result := True;
          Exit;
        end;
      until not FindNext(Entry);
    finally
      FindClose(Entry);
    end;
  end;
end;

function OfferWallpapers: Boolean;
begin
  Result := not PortableUpdate and
    (ExpandConstant('{param:STARDESKUPDATE|0}') <> '1') and
    not FileExists(ExpandConstant('{app}\StarDesk.exe')) and
    not FileExists(ExpandConstant('{app}\StarDeskEngine.exe')) and
    not RegKeyExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\cn.xzncraft.StarDesk_is1') and
    not HasWallpaperLibrary;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  FirstInstall := OfferWallpapers;
  Result := '';
end;

function FreshInstall: Boolean;
begin
  Result := FirstInstall and not HasWallpaperLibrary;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Folder: String;
  ResultCode: Integer;
begin
  if (CurStep = ssPostInstall) and (not PortableUpdate) and
     ((not FirstInstall) or (not WizardIsTaskSelected('wallpapers'))) then begin
    Folder := ExpandConstant('{app}\Wallpapers');
    if ForceDirectories(Folder) and not FileExists(Folder + '\.defaults-initialized') then
      SaveStringToFile(Folder + '\.defaults-initialized', '', False);
  end;
  // Manual setup may finish without launching the app. In-app upgrades
  // wait for a successful restart, especially when extracting to staging.
  if (CurStep = ssDone) and (not PortableUpdate) and
     (ExpandConstant('{param:STARDESKUPDATE|0}') <> '1') then
    Exec(ExpandConstant('{app}\StarDesk.exe'), '--cleanup-updates',
      ExpandConstant('{app}'), SW_HIDE, ewNoWait, ResultCode);
end;
