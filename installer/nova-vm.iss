#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\\artifacts\\payload"
#endif
#ifndef OutputDir
  #define OutputDir "output"
#endif

[Setup]
AppId={{B73A42F1-8D16-4BCE-9D12-5F5B8A2C6E41}
AppName=NOVA VM
AppVersion={#AppVersion}
AppPublisher=NOVA VM Project
DefaultDirName={localappdata}\\Programs\\NOVA VM
DefaultGroupName=NOVA VM
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64
ArchitecturesInstallIn64BitMode=x64
OutputDir={#OutputDir}
OutputBaseFilename=nova-vm-setup-{#AppVersion}-windows-x64
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\\nova-desktop.exe
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked

[Files]
Source: "{#SourceDir}\\nova-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\\nova-cli.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\\NOVA VM"; Filename: "{app}\\nova-desktop.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\\NOVA VM"; Filename: "{app}\\nova-desktop.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\\nova-desktop.exe"; Description: "Launch NOVA VM"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent
