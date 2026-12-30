; The Windows installer of Glint (Inno Setup 6). Built by scripts/release-windows.ps1:
;
;   iscc /DAppVersion=0.2.0 /DSourceDir=C:\...\target\bundle\Glint /DOutputDir=C:\...\dist ^
;        /DOutputName=Glint-0.2.0-windows-x86_64-setup packaging\windows\glint.iss
;
; It installs for the person who runs it, without administrator rights, into
; %LOCALAPPDATA%\Programs\Glint. Glint updates itself in that folder, so the folder
; has to be one its user can write: that is why there is no "for all users" choice
; and no choice of folder.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\target\bundle\Glint"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif
#ifndef OutputName
  #define OutputName "Glint-" + AppVersion + "-windows-x86_64-setup"
#endif

[Setup]
; Identifies Glint to Windows across versions (the uninstall entry, an upgrade
; over an installed copy). Never change it.
AppId={{3F1F3C24-2822-4155-B9CD-EC93515BCBAB}
AppName=Glint
AppVersion={#AppVersion}
AppVerName=Glint {#AppVersion}
AppPublisher=Glint
AppPublisherURL=https://tryglint.dev
AppSupportURL=https://tryglint.dev
DefaultDirName={localappdata}\Programs\Glint
DisableDirPage=yes
DefaultGroupName=Glint
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir={#OutputDir}
OutputBaseFilename={#OutputName}
SetupIconFile=..\..\assets\brand\app-icon.ico
UninstallDisplayIcon={app}\Glint.exe
UninstallDisplayName=Glint
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
; An installed Glint that is running is closed before its files are replaced.
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Glint"; Filename: "{app}\Glint.exe"
Name: "{autodesktop}\Glint"; Filename: "{app}\Glint.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\Glint.exe"; Description: "{cm:LaunchProgram,Glint}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; What Glint's own updates left in its folder: files of later versions, and the
; parts of an earlier one set aside while it ran (*.old-<pid>).
Type: filesandordirs; Name: "{app}"
