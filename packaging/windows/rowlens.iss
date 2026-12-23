; Inno Setup script for Rowlens (Windows x86_64)
; Build via scripts/package-windows.ps1 or:
;   iscc /DMyAppVersion=0.1.0 packaging/windows/rowlens.iss

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

[Setup]
AppId={{8F9B3C2E-4A71-4D8C-9E2B-7B1E4C5A6D90}
AppName=Rowlens
AppVersion={#MyAppVersion}
AppPublisher=Rowlens Developers
AppPublisherURL=https://github.com/tyha2404/rowlens
AppSupportURL=https://github.com/tyha2404/rowlens/issues
DefaultDirName={autopf}\Rowlens
DefaultGroupName=Rowlens
AllowNoIcons=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=rowlens-{#MyAppVersion}-windows-x86_64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "addtopath"; Description: "Add Rowlens to PATH"; GroupDescription: "Additional tasks:"

[Files]
Source: "..\..\target\release\rowlens.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\THIRD_PARTY_LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Rowlens"; Filename: "{app}\rowlens.exe"
Name: "{group}\{cm:UninstallProgram,Rowlens}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Rowlens"; Filename: "{app}\rowlens.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Tasks: addtopath; Check: NeedsAddPath(ExpandConstant('{app}'))

[Run]
Filename: "{app}\rowlens.exe"; Description: "{cm:LaunchProgram,Rowlens}"; Flags: nowait postinstall skipifsilent

[Code]
function NeedsAddPath(Param: string): boolean;
var
  OrigPath: string;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath) then
  begin
    Result := True;
    exit;
  end;
  Result := Pos(';' + Uppercase(Param) + ';', ';' + Uppercase(OrigPath) + ';') = 0;
end;
