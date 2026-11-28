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

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\OwnCut"; Filename: "{app}\owncut.exe"
Name: "{autodesktop}\OwnCut"; Filename: "{app}\owncut.exe"; Tasks: desktopicon

[Run]
; No "skipifsilent": a silent update has to start the new version again.
Filename: "{app}\owncut.exe"; Description: "{cm:LaunchProgram,OwnCut}"; Flags: nowait postinstall
