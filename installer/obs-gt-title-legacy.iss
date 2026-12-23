; Legacy Windows installer for the GT Title OBS plugin (OBS 30-32 / OBS 33 Legacy folder).
; Version and DLL path can be overridden: ISCC /DMyAppVersion=1.2.3 /DDllSource=...\obs_gt_title.dll

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

#ifndef DllSource
  #define DllSource "..\target\release\obs_gt_title.dll"
#endif

[Setup]
AppId={{8F5B0D32-7C49-4016-AE25-3D9F6B8C1074}
AppName=GT Title for OBS Studio (Legacy)
AppVersion={#MyAppVersion}
AppPublisher=MikanseiLaboratory
AppPublisherURL=https://github.com/MikanseiLaboratory/obs-gt-title
AppSupportURL=https://github.com/MikanseiLaboratory/obs-gt-title/issues
AppUpdatesURL=https://github.com/MikanseiLaboratory/obs-gt-title/releases
VersionInfoVersion={#MyAppVersion}.0
VersionInfoProductName=GT Title for OBS Studio (Legacy)
DefaultDirName={commonappdata}\obs-gt-title-legacy
DisableDirPage=yes
DisableProgramGroupPage=yes
UninstallFilesDir={commonappdata}\obs-gt-title-legacy
OutputDir=..\dist\obs-gt-title-windows-installer
OutputBaseFilename=obs-gt-title-{#MyAppVersion}-windows-legacy-setup
Compression=zip
SolidCompression=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
MinVersion=10.0
WizardStyle=modern
LicenseFile=..\LICENSE
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"

[Files]
Source: "{#DllSource}"; DestDir: "{code:ObsPluginDir}"; DestName: "obs_gt_title.dll"; Flags: ignoreversion

[Messages]
en.FinishedLabel=GT Title (Legacy) has been installed to the OBS Studio 64-bit legacy plugin directory (obs-plugins\64bit).%n%nPlease restart OBS Studio and add "GT Title" from the Sources list.
ja.FinishedLabel=GT Title (Legacy) を OBS Studio の 64bit 旧プラグインフォルダ (obs-plugins\64bit) にインストールしました。%n%nOBS Studio を再起動後、ソース一覧から「GT Title」を追加してください。

[Code]
function ObsPluginDir(Param: string): string;
var
  Root: string;
begin
  Root := '';
  if RegQueryStringValue(HKLM64, 'SOFTWARE\OBS Studio', '', Root) and (Root <> '') then
    Result := AddBackslash(Root) + 'obs-plugins\64bit'
  else
    Result := ExpandConstant('{autopf}\obs-studio\obs-plugins\64bit');
end;
