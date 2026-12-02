; Zurfer installer (Inno Setup 6). Per-user: no admin rights, installs to
; %LOCALAPPDATA%\Programs\Zurfer, adds a Start menu shortcut and an
; uninstaller. Built by the release workflow:
;   set ZURFER_VERSION=0.3.0 && iscc installer\zurfer.iss
; Expects the release exe in target\release and the packaged licence files
; in dist\zurfer-v<version>.

#define AppVersion GetEnv("ZURFER_VERSION")
#if AppVersion == ""
  #error Set ZURFER_VERSION (e.g. 0.3.0)
#endif
#define Package "..\dist\zurfer-v" + AppVersion

[Setup]
AppId={{021760E2-9C22-4C7E-92BA-BD54107C653C}
AppName=Zurfer
AppVersion={#AppVersion}
AppVerName=Zurfer {#AppVersion}
AppPublisher=Zurfer contributors
AppPublisherURL=https://github.com/danielmonge25/Zurfer
AppSupportURL=https://github.com/danielmonge25/Zurfer/issues
DefaultDirName={localappdata}\Programs\Zurfer
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=zurfer-v{#AppVersion}-windows-x64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\zurfer.exe
UninstallDisplayName=Zurfer

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "..\target\release\zurfer.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Package}\THIRD_PARTY_LICENSES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Package}\FILTER_LISTS.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Zurfer"; Filename: "{app}\zurfer.exe"
Name: "{userdesktop}\Zurfer"; Filename: "{app}\zurfer.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\zurfer.exe"; Description: "Start Zurfer"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Settings and the filter-list cache: leave nothing behind.
Type: filesandordirs; Name: "{userappdata}\Zurfer"
