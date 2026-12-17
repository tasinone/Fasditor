; Inno Setup script for Fasditor (per-user setup.exe).
; Built by scripts\build-installers.ps1; version is passed as /DAppVersion.

#ifndef AppVersion
  #define AppVersion "0.2.0"
#endif
#define AppName "Fasditor"
#define AppPublisher "tasinone"
#define AppUrl "https://github.com/tasinone/Fasditor"
#define AppExe "fasditor.exe"

[Setup]
AppId={{B7E4B2F1-3C1D-4C6E-9A5B-2F8E6C1D4A77}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\..\dist
OutputBaseFilename=Fasditor_{#AppVersion}_x64-setup
SetupIconFile=..\..\assets\icon.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
LicenseFile=..\..\LICENSE
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "contextmenu"; Description: "Add to context menu"; GroupDescription: "Explorer integration:"
Name: "associate"; Description: "Set as default editor"; GroupDescription: "Explorer integration:"
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Explorer integration:"

[Files]
Source: "..\..\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; WorkingDir: "{app}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; WorkingDir: "{app}"; Tasks: desktopicon

[Registry]
; Context menu: files, folders, folder background.
Root: HKCU; Subkey: "Software\Classes\*\shell\Fasditor"; ValueType: string; ValueData: "Open with Fasditor"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\*\shell\Fasditor"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#AppExe}"; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\*\shell\Fasditor\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\shell\Fasditor"; ValueType: string; ValueData: "Open with Fasditor"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\shell\Fasditor"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#AppExe}"; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\shell\Fasditor\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\Fasditor"; ValueType: string; ValueData: "Open with Fasditor"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\Fasditor"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#AppExe}"; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\Fasditor\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%V"""; Tasks: contextmenu
; "Open with" dialog entry.
Root: HKCU; Subkey: "Software\Classes\Applications\fasditor.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Fasditor"; Flags: uninsdeletekey; Tasks: associate
Root: HKCU; Subkey: "Software\Classes\Applications\fasditor.exe\DefaultIcon"; ValueType: string; ValueData: "{app}\{#AppExe},0"; Tasks: associate
Root: HKCU; Subkey: "Software\Classes\Applications\fasditor.exe\shell\open\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""; Tasks: associate
; ProgID and capabilities for Settings > Default apps.
Root: HKCU; Subkey: "Software\Classes\Fasditor.Text"; ValueType: string; ValueData: "Text file"; Flags: uninsdeletekey; Tasks: associate
Root: HKCU; Subkey: "Software\Classes\Fasditor.Text\DefaultIcon"; ValueType: string; ValueData: "{app}\{#AppExe},0"; Tasks: associate
Root: HKCU; Subkey: "Software\Classes\Fasditor.Text\shell\open\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor"; ValueType: none; Flags: uninsdeletekey; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Fasditor"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "A small, fast code editor."; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\{#AppExe},0"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".txt"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".md"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".json"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".js"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".ts"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".html"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".css"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".py"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".rs"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".toml"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".xml"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".php"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".yml"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".yaml"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".ini"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".log"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\Fasditor\Capabilities\FileAssociations"; ValueType: string; ValueName: ".csv"; ValueData: "Fasditor.Text"; Tasks: associate
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Fasditor"; ValueData: "Software\Fasditor\Capabilities"; Flags: uninsdeletevalue; Tasks: associate

[Code]
function UpdateReadyMemo(Space, NewLine, MemoUserInfoInfo, MemoDirInfo,
  MemoTypeInfo, MemoComponentsInfo, MemoGroupInfo, MemoTasksInfo: String): String;
begin
  Result := MemoDirInfo;
end;

[Run]
Filename: "{app}\{#AppExe}"; Description: "Launch Fasditor"; Flags: nowait postinstall skipifsilent
