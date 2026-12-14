#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef AppId
  #define AppId "{{79D3E5F8-66B6-4477-A601-12FA78B9D2C1}"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

[Setup]
AppId={#AppId}
AppName=Aurora Crosshair Rust
AppVersion={#AppVersion}
AppPublisher=Aurora
DefaultDirName={localappdata}\Programs\Aurora Crosshair Rust
DefaultGroupName=Aurora Crosshair Rust
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir={#OutputDir}
OutputBaseFilename=Aurora-Crosshair-Rust-Setup-{#AppVersion}-x64
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\aurora-crosshair-rust.exe
CloseApplications=yes
CloseApplicationsFilter=*.exe,*.dll
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked

[Files]
Source: "..\target\release\aurora-crosshair-rust.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\ingame\target\release\aurora_ingame.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\ingame\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\AuroraCrosshairDX\resources\crosshairs\*"; DestDir: "{app}\AuroraCrosshairDX\resources\crosshairs"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Aurora Crosshair Rust"; Filename: "{app}\aurora-crosshair-rust.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\Aurora Crosshair Rust"; Filename: "{app}\aurora-crosshair-rust.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\aurora-crosshair-rust.exe"; Description: "Launch Aurora Crosshair Rust"; Flags: nowait postinstall skipifsilent

; Settings are stored outside {app}; installation and uninstall leave them alone.
