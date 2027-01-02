#ifndef AppVersion
  #define AppVersion "1.0.0"
#endif
#ifndef NumericVersion
  #define NumericVersion "1.0.0.0"
#endif

#define AppName "RiotMobile-2FA-RS"
#define AppExeName "RiotMobile-2FA-RS.exe"
#define AppPublisher "Regan"
#define AppURL "https://github.com/Regan/RiotMobile-2FA-RS"
#define AppUserModelId "regan.riotmobile2fa.rs"

[Setup]
AppId={{B7A8C91E-4D3F-4E2A-9F1B-8C5E2D6A3B71}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
VersionInfoVersion={#NumericVersion}
VersionInfoProductName={#AppName}
VersionInfoProductVersion={#NumericVersion}
VersionInfoDescription=RiotMobile-2FA-RS Setup
VersionInfoCopyright=MIT License - Regan
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=RiotMobile-2FA-RS-setup
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
LicenseFile=..\LICENSE
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
ChangesEnvironment=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "autostart"; Description: "Start {#AppName} silently in the system tray when Windows starts"; GroupDescription: "Startup:"; Flags: unchecked

[Files]
Source: "..\target\release\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"; AppUserModelID: "{#AppUserModelId}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon; AppUserModelID: "{#AppUserModelId}"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#AppName}"; ValueData: """{app}\{#AppExeName}"" --minimized"; Tasks: autostart; Check: WriteStartupEntry

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(AppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\{#AppExeName}"; Flags: nowait skipifnotsilent

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{B7A8C91E-4D3F-4E2A-9F1B-8C5E2D6A3B71}_is1';
  CloseMessage = 'Finish saving any pending Riot account, then quit {#AppName} from the tray and retry.';
var
  ExistingInstall: Boolean;
  OtherStartupCommand: String;

function InitializeSetup: Boolean;
begin
  ExistingInstall := RegKeyExists(HKCU, UninstallKey);
  Result := True;
end;

function WriteStartupEntry: Boolean;
begin
  Result := not (WizardSilent and ExistingInstall);
end;

function IsInstalledCommand(Command: String): Boolean;
begin
  Result := CompareText(Trim(Command), ExpandConstant('"{app}\{#AppExeName}" --minimized')) = 0;
end;

function StopRunningInstance: Boolean;
var
  ExePath: String;
  ResultCode: Integer;
begin
  ExePath := ExpandConstant('{app}\{#AppExeName}');
  Result := True;
  if FileExists(ExePath) then
  begin
    Result := Exec(ExePath, '--quit', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    if Result then
      Result := ResultCode = 0;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not StopRunningInstance then
    Result := CloseMessage;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    if not StopRunningInstance then
      SuppressibleMsgBox(CloseMessage, mbInformation, MB_OK, IDOK);
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  VaultDir: String;
  RunValue: String;
begin
  if CurUninstallStep = usUninstall then
  begin
    if not StopRunningInstance then
    begin
      SuppressibleMsgBox(CloseMessage, mbError, MB_OK, IDOK);
      Abort;
    end;
    { Older uninstall logs may still contain an unconditional Run-value deletion. }
    if RegQueryStringValue(HKCU, RunKey, '{#AppName}', RunValue) then
      if not IsInstalledCommand(RunValue) then
        OtherStartupCommand := RunValue;
  end
  else if CurUninstallStep = usPostUninstall then
  begin
    if RegQueryStringValue(HKCU, RunKey, '{#AppName}', RunValue) then
    begin
      if IsInstalledCommand(RunValue) then
        RegDeleteValue(HKCU, RunKey, '{#AppName}');
    end
    else if OtherStartupCommand <> '' then
      RegWriteStringValue(HKCU, RunKey, '{#AppName}', OtherStartupCommand);

    VaultDir := ExpandConstant('{userappdata}\{#AppName}');
    if (not UninstallSilent) and DirExists(VaultDir) then
    begin
      if MsgBox(
        'Do you also want to remove your encrypted 2FA vault and settings in:' + #13#10 +
        VaultDir + #13#10#13#10 +
        'Choose No (recommended) to keep your saved accounts for a future reinstall or portable copy.',
        mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      begin
        DelTree(VaultDir, True, True, True);
      end;
    end;
  end;
end;
