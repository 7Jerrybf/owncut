; OwnCut installer. Built by packaging\package.ps1, which passes Version and Stage.
; Installs for the current user only, so no administrator rights are needed.

[Setup]
AppId={{7B1E6C2A-4F0D-4C55-9E8B-3A2D9F61C7B4}
AppName=OwnCut
AppVersion={#Version}
AppPublisher=7Jerrybf
AppPublisherURL=https://github.com/7Jerrybf/owncut
AppSupportURL=https://github.com/7Jerrybf/owncut/issues
DefaultDirName={localappdata}\Programs\OwnCut
PrivilegesRequired=lowest
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputBaseFilename=OwnCut-Setup-{#Version}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
UninstallDisplayIcon={app}\owncut.exe

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
; Checked by default. The program verifies each download against a pinned SHA-256.
Name: "ffmpeg"; Description: "FFmpeg：匯入與匯出影片必要（下載約 105 MB，GPL 授權）"; GroupDescription: "安裝時下載（需要網路）："
Name: "deno"; Description: "Deno：下載 YouTube 影片需要（下載約 43 MB）"; GroupDescription: "安裝時下載（需要網路）："

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\OwnCut"; Filename: "{app}\owncut.exe"
Name: "{autodesktop}\OwnCut"; Filename: "{app}\owncut.exe"; Tasks: desktopicon

[Run]
; Each opens a console window showing progress. Items already available are skipped.
; A failure does not undo the installation; the program offers the download again.
; Silent runs are updates, which must not stop to download anything.
Filename: "{app}\owncut.exe"; Parameters: "setup ffmpeg --pause-on-error"; StatusMsg: "正在下載 FFmpeg…"; Tasks: ffmpeg; Check: not WizardSilent; Flags: waituntilterminated
Filename: "{app}\owncut.exe"; Parameters: "setup deno --pause-on-error"; StatusMsg: "正在下載 Deno…"; Tasks: deno; Check: not WizardSilent; Flags: waituntilterminated
; No "skipifsilent": a silent update has to start the new version again.
Filename: "{app}\owncut.exe"; Description: "{cm:LaunchProgram,OwnCut}"; Flags: nowait postinstall
