; Windows installer for Hermit, built with Inno Setup:
;
;   iscc /DAppVersion=<version> /DBinary=<path to hermit.exe> /O<out-dir> packaging\windows\hermit.iss
;
; Installs for the current user only, so it needs no administrator rights.

#ifndef AppVersion
  #error Pass the version with /DAppVersion=<version>
#endif
#ifndef Binary
  #error Pass the built executable with /DBinary=<path>
#endif
; Windows' file version takes numbers only: a nightly's 1.2.4-nightly29853462 is 1.2.4.
#if Pos("-", AppVersion) > 0
  #define AppVersionCore Copy(AppVersion, 1, Pos("-", AppVersion) - 1)
#else
  #define AppVersionCore AppVersion
#endif

[Setup]
; Identifies Hermit to Windows across versions, so an upgrade replaces it. Never change it.
AppId={{79C355B7-878E-49CE-9858-E9F97C0EB798}
AppName=Hermit
AppVersion={#AppVersion}
AppVerName=Hermit {#AppVersion}
VersionInfoVersion={#AppVersionCore}
AppPublisher=Hermit
AppPublisherURL=https://github.com/msvdaamen/hermit
AppSupportURL=https://github.com/msvdaamen/hermit/issues
DefaultDirName={autopf}\Hermit
DisableProgramGroupPage=yes
DisableDirPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputBaseFilename=Hermit-{#AppVersion}-windows-x64-setup
SetupIconFile=hermit.ico
UninstallDisplayIcon={app}\hermit.ico
UninstallDisplayName=Hermit
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
; PrepareToInstall stops a running Hermit itself.
CloseApplications=no

[Tasks]
Name: "startup"; Description: "Start Hermit when I sign in"

[Files]
Source: "{#Binary}"; DestDir: "{app}"; DestName: "hermit.exe"; Flags: ignoreversion
Source: "hermit.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Hermit"; Filename: "{app}\hermit.exe"; IconFilename: "{app}\hermit.ico"

[Registry]
; The value Hermit's own "Start at sign-in" setting turns on and off (src/autostart/windows.rs).
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Hermit"; ValueData: """{app}\hermit.exe"""; Tasks: startup

[InstallDelete]
; Earlier installers started Hermit from a Startup folder shortcut; the Run value replaces it.
Type: files; Name: "{userstartup}\Hermit.lnk"

[Run]
Filename: "{app}\hermit.exe"; Description: "Start Hermit"; Flags: nowait postinstall

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/f /im hermit.exe"; Flags: runhidden; RunOnceId: "StopHermit"

[Code]
// Hermit has no window to close, so stop it before replacing hermit.exe.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/f /im hermit.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Result := '';
end;

// Hermit may have added itself to the Run key from its settings, which the
// [Registry] section does not know about, so remove it here.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
  begin
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Hermit');
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run', 'Hermit');
  end;
end;
