; Inno Setup 6 installer script for FirmX
; Version is passed automatically by build_installer.ps1 via /DMyAppVersion=X.Y.Z

#ifndef MyAppVersion
  #define MyAppVersion "1.0.0"
#endif

#define MyAppName "FirmX"
#define MyAppPublisher "FirmX"
#define MyAppExeName "FirmX.exe"

[Setup]
AppId={{8E5F24B1-4F29-4B1C-9E3A-7710A6B4D108}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} v{#MyAppVersion}
AppPublisher={#MyAppPublisher}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DefaultDirName={autopf}\FirmX
UsePreviousAppDir=no
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=admin
OutputDir=dist
OutputBaseFilename=FirmX-Setup-v{#MyAppVersion}
SetupIconFile=assets\app_icon.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=force
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "autostart"; Description: "Start FirmX with Windows"; GroupDescription: "Startup:"

[Files]
Source: "target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "target\release\robx_dsp.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "fix_usb_disconnects.ps1"; DestDir: "{app}"; Flags: ignoreversion
Source: "assets\app_icon.ico"; DestDir: "{app}\assets"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\assets\app_icon.ico"; AppUserModelID: "FirmX.App"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\assets\app_icon.ico"; AppUserModelID: "FirmX.App"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "FirmX"; ValueData: """{app}\{#MyAppExeName}"" --minimized"; Flags: uninsdeletevalue; Tasks: autostart
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\FirmX.App"; ValueType: string; ValueName: "DisplayName"; ValueData: "FirmX"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\FirmX.App"; ValueType: string; ValueName: "IconUri"; ValueData: "{app}\assets\app_icon.ico"
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\FirmX.App"; ValueType: string; ValueName: "IconBackgroundColor"; ValueData: "FF060607"
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\FirmX.App"; ValueType: dword; ValueName: "ShowInSettings"; ValueData: "1"

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[Code]
procedure RemoveEqApoStartMenuFolders(RootDir: String);
var
  FindRec: TFindRec;
begin
  if (RootDir <> '') and DirExists(RootDir) then
  begin
    if FindFirst(AddBackslash(RootDir) + 'Equalizer APO*', FindRec) then
    begin
      try
        repeat
          if (FindRec.Attributes and FILE_ATTRIBUTE_DIRECTORY) <> 0 then
          begin
            if (FindRec.Name <> '.') and (FindRec.Name <> '..') then
              DelTree(AddBackslash(RootDir) + FindRec.Name, True, True, True);
          end;
        until not FindNext(FindRec);
      finally
        FindClose(FindRec);
      end;
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  ResultCode: Integer;
  HasEqApo: Boolean;
  LegacySettings, DataDir, NewSettings: String;
begin
  if CurStep = ssPostInstall then
  begin
    // Preserve existing settings when migrating from legacy per-user %LOCALAPPDATA%\Programs\FirmX
    LegacySettings := ExpandConstant('{localappdata}\Programs\FirmX\settings.json');
    DataDir := ExpandConstant('{userappdata}\FirmX');
    NewSettings := AddBackslash(DataDir) + 'settings.json';
    if FileExists(LegacySettings) and (not FileExists(NewSettings)) then
    begin
      ForceDirectories(DataDir);
      FileCopy(LegacySettings, NewSettings, False);
    end;

    HasEqApo := RegKeyExists(HKEY_LOCAL_MACHINE, 'SOFTWARE\EqualizerAPO') or
                FileExists(ExpandConstant('{commonpf}\EqualizerAPO\UpdateChecker.exe'));
    if HasEqApo then
    begin
      // Suppress the broken HTTP 204 "illegal value" popup from Equalizer APO UpdateChecker
      RegWriteStringValue(
        HKEY_CURRENT_USER,
        'Software\EqualizerAPO\Update Checker',
        'hideFailureMessage',
        'true'
      );

      // Disable the scheduled task directly (installer already runs as Administrator)
      Exec(
        'schtasks.exe',
        '/Change /TN "EqualizerAPOUpdateChecker" /DISABLE',
        '',
        SW_HIDE,
        ewWaitUntilTerminated,
        ResultCode
      );

      // Remove redundant Start Menu shortcuts so Equalizer APO stops cluttering Windows Search
      // (keeps the audio engine DLL, config, and uninstaller intact & transparent).
      RemoveEqApoStartMenuFolders(ExpandConstant('{userprograms}'));
      RemoveEqApoStartMenuFolders(ExpandConstant('{commonprograms}'));
    end;
  end;
end;

procedure RemoveRobxEngineHooks();
var
  PsCmd: String;
  ResultCode: Integer;
begin
  PsCmd := '-NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -Command "' +
    '$apoClsids = @(''{EACD2258-FCAC-4FF4-B36D-419E924A6D79}'',''{EC1CC9CE-FAED-4822-828A-82A81A6F018F}'',''{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}''); ' +
    '$apoNames = @(''{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},1'',''{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},2'',''{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},5'',''{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},6'',''{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},7'',''{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},13'',''{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},14'',''{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},15''); ' +
    '$childRoot = ''HKLM:\SOFTWARE\EqualizerAPO\Child APOs''; ' +
    'foreach ($flow in @(''Render'',''Capture'')) { ' +
      '$base = ''HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\'' + $flow; ' +
      'foreach ($dev in (Get-ChildItem -Path $base -ErrorAction SilentlyContinue)) { ' +
        '$fx = $dev.PSPath + ''\FxProperties''; ' +
        'if (-not (Test-Path $fx)) { continue }; ' +
        '$ch = Join-Path $childRoot $dev.PSChildName; ' +
        '$props = Get-ItemProperty -Path $fx -ErrorAction SilentlyContinue; ' +
        '$chProps = if (Test-Path $ch) { Get-ItemProperty -Path $ch -ErrorAction SilentlyContinue } else { $null }; ' +
        'foreach ($nm in $apoNames) { ' +
          '$cur = $props.$nm; ' +
          '$hit = $false; ' +
          'if ($cur -is [string] -and $apoClsids -contains $cur) { $hit = $true }; ' +
          'if ($cur -is [array] -and ($cur | Where-Object { $apoClsids -contains $_ })) { $hit = $true }; ' +
          'if ($hit) { ' +
            'if ($chProps -and $null -ne $chProps.$nm) { ' +
              'try { Set-ItemProperty -Path $fx -Name $nm -Value $chProps.$nm -ErrorAction SilentlyContinue } catch {} ' +
            '} else { ' +
              'try { Remove-ItemProperty -Path $fx -Name $nm -ErrorAction SilentlyContinue } catch {} ' +
            '} ' +
          '} ' +
        '} ' +
      '} ' +
    '}; ' +
    'Stop-Service -Name audiosrv -Force -ErrorAction SilentlyContinue; ' +
    '$engDll = ''' + ExpandConstant('{app}\engine\EqualizerAPO.dll') + '''; ' +
    'if (Test-Path $engDll) { Start-Process -FilePath ''regsvr32.exe'' -ArgumentList @(''/u'',''/s'',$engDll) -Wait -WindowStyle Hidden }; ' +
    'Remove-Item -Path ''HKLM:\SOFTWARE\EqualizerAPO'' -Recurse -Force -ErrorAction SilentlyContinue; ' +
    '$engDir = ''' + ExpandConstant('{app}\engine') + '''; ' +
    'if (Test-Path $engDir) { Remove-Item -Path $engDir -Recurse -Force -ErrorAction SilentlyContinue }; ' +
    'Start-Service -Name audiosrv -ErrorAction SilentlyContinue"';
  Exec('powershell.exe', PsCmd, '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  EqUninst: String;
  ResultCode: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    // Cleanly detach & unregister DLL-only RobX Engine (Equalizer APO GPLv2) before removing {app}
    if DirExists(ExpandConstant('{app}\engine')) or RegKeyExists(HKEY_LOCAL_MACHINE, 'SOFTWARE\EqualizerAPO') then
      RemoveRobxEngineHooks();
  end
  else if CurUninstallStep = usPostUninstall then
  begin
    EqUninst := ExpandConstant('{commonpf}\EqualizerAPO\Uninstall.exe');
    if FileExists(EqUninst) then
      Exec(EqUninst, '/S', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  end;
end;
