; ForgeDock installer (Inno Setup 6). Per-user: no administrator rights needed.
;
; ForgeDock updates an installed copy by running this setup with
;   /SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS [/ALLUSERS] /LOG=...
; from a helper (a copy of ForgeDock outside {app}) that waits for ForgeDock
; to close first and starts it again when the setup has finished. So the
; [Run] entry below stays "skipifsilent": the helper does the relaunch.
; A ForgeDock that is still running (a second window, say) is closed by
; CloseApplications (Restart Manager), which /CLOSEAPPLICATIONS allows in
; silent mode. There is deliberately no AppMutex: in silent mode it would
; make the update fail instead of closing the other window.

#ifndef AppVersion
  #define AppVersion "1.3.1"
#endif
; The cargo target folder (scripts\package.ps1 passes CARGO_TARGET_DIR when it is set).
#ifndef TargetDir
  #define TargetDir "..\target"
#endif

[Setup]
AppId={{4D9A2C67-E1B5-4A83-9F20-6C3B8D17A5E4}
AppName=ForgeDock
AppVersion={#AppVersion}
AppVerName=ForgeDock {#AppVersion}
AppPublisher=Zheer Khalid
AppPublisherURL=https://zheer.dev
AppSupportURL=https://github.com/zheerkhalid/forgedock
AppUpdatesURL=https://github.com/zheerkhalid/forgedock/releases
DefaultDirName={autopf}\ForgeDock
DefaultGroupName=ForgeDock
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
; /ALLUSERS on the command line updates a copy installed for all users
; (Windows asks for permission); a per-user copy stays per-user.
PrivilegesRequiredOverridesAllowed=commandline
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=ForgeDock-Setup
SetupIconFile={#TargetDir}\forgedock.ico
UninstallDisplayIcon={app}\ForgeDock.exe
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
LicenseFile=..\LICENSE
VersionInfoVersion={#AppVersion}
VersionInfoCompany=Zheer Khalid (zheer.dev)
VersionInfoDescription=ForgeDock Setup

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#TargetDir}\release\ForgeDock.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{group}\ForgeDock"; Filename: "{app}\ForgeDock.exe"
Name: "{group}\Uninstall ForgeDock"; Filename: "{uninstallexe}"
Name: "{autodesktop}\ForgeDock"; Filename: "{app}\ForgeDock.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\ForgeDock.exe"; Description: "{cm:LaunchProgram,ForgeDock}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\ForgeDock\cache"
Type: filesandordirs; Name: "{localappdata}\ForgeDock\downloads"
