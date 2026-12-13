#define Version "1.1.1"
[Setup]
AppId={{197036FF-46F4-44D7-92B9-AFEF7A36B9C9}
AppName=ProcDoze
AppVersion={#Version}
AppVerName=ProcDoze {#Version}
AppPublisher=ProcDoze
DefaultDirName={autopf}\ProcDoze
DisableDirPage=yes
UsePreviousAppDir=no
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.22000
PrivilegesRequired=admin
SetupIconFile=procdoze.ico
UninstallDisplayIcon={app}\bin\ProcDoze.exe
OutputDir=..
OutputBaseFilename=ProcDoze-{#Version}-win-x64
VersionInfoVersion={#Version}.0
WizardStyle=modern
Compression=lzma2/fast
SolidCompression=yes
CloseApplications=no
RestartApplications=no
ShowLanguageDialog=no
LanguageDetectionMethod=uilanguage
DisableWelcomePage=yes
#ifdef Signed
SignTool=release
SignedUninstaller=yes
#endif
[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "korean"; MessagesFile: "compiler:Languages\Korean.isl"
[Files]
Source: "ProcDoze.exe"; DestDir: "{app}\bin"; Flags: ignoreversion; AfterInstall: StartCore
Source: "README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion
[Registry]
Root: HKLM64; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "ProcDoze"; ValueData: """{app}\bin\ProcDoze.exe"" --tray"; Flags: uninsdeletevalue
[Icons]
Name: "{commonprograms}\ProcDoze"; Filename: "{app}\bin\ProcDoze.exe"; WorkingDir: "{app}"
[Run]
Filename: "{app}\bin\ProcDoze.exe"; Parameters: "--tray"; Flags: nowait runasoriginaluser
[Code]
const
  ServiceKey = 'SYSTEM\CurrentControlSet\Services\ProcDoze';
  OldTask = 'ProcDoze Tray';
var
  Existing, Prepared, Created, OldEnabled, Legacy, Switched, OriginalConfig, Completed, WasRunning: Boolean;
  OldStart: Cardinal;
  Task: Variant;
function IsWindowVisible(H: HWND):LongBool;
  external 'IsWindowVisible@user32.dll stdcall';
function PreviousExe:String;
begin
  Result:=ExpandConstant('{autopf}\ProcDoze\ProcDoze.exe');
end;
function AppExe: String;
begin
  Result := ExpandConstant('{autopf}\ProcDoze\bin\ProcDoze.exe');
end;
function AllowedService: Boolean;
var S: String;
begin
  Result := not RegKeyExists(HKLM64, ServiceKey) or
    (RegQueryStringValue(HKLM64,ServiceKey,'ImagePath',S) and
      ((CompareText(S, '"' + AppExe + '" --service')=0) or (CompareText(S, '"' + PreviousExe + '" --service')=0)));
end;
function RunHidden(ProgramName, Args: String): Boolean;
var Code: Integer;
begin
  Result := Exec(ProgramName,Args,'',SW_HIDE,ewWaitUntilTerminated,Code) and (Code=0);
end;
function SC(Line: String): Boolean;
begin
  Result := RunHidden(ExpandConstant('{sys}\sc.exe'),Line);
end;
function State: Integer;
var Svc, Items, Entry, Locator: Variant;
begin
  Result := -1;
  Locator:=CreateOleObject('WbemScripting.SWbemLocator');
  Svc:=Locator.ConnectServer('.', 'root\CIMV2');
  Items := Svc.ExecQuery('SELECT State FROM Win32_Service WHERE Name=''ProcDoze''');
  if Items.Count=0 then begin Result := 0; exit; end;
  Entry := Items.ItemIndex(0);
  if Entry.State='Stopped' then Result:=1 else if Entry.State='Running' then Result:=2;
end;
function StopService: Boolean;
var I: Integer;
begin
  Result:=True;
  if (not RegKeyExists(HKLM64, ServiceKey)) or (State=1) then exit;
  SC('stop ProcDoze');
  for I:=1 to 35 do begin Sleep(200); if State=1 then exit; end;
  Result:=False;
end;
function LegacyTask: Boolean;
var Scheduler, Folder, Action: Variant;
begin
  Result:=False;
  Scheduler:=CreateOleObject('Schedule.Service');
  Scheduler.Connect();
  Folder:=Scheduler.GetFolder('\');
  try Task:=Folder.GetTask(OldTask); except exit; end;
  Action:=Task.Definition.Actions.Item(1);
  if (CompareText(Action.Path,PreviousExe)<>0) or (Action.Arguments<>'--tray') then exit;
  OldEnabled:=Task.Enabled;
  Result:=True;
end;
function InitializeSetup: Boolean;
begin
  Result:=AllowedService;
  if not Result then MsgBox('The name ProcDoze is used by another service.',mbError,MB_OK);
end;
function PrepareToInstall(var NeedsRestart: Boolean): String;
var OldVersion: Int64; Tmp, Image: String;
begin
  Result:='';
  if Prepared then exit;
  ExtractTemporaryFile('ProcDoze.exe');
  Tmp:=ExpandConstant('{tmp}\ProcDoze.exe');
  if not RunHidden(Tmp,'--compat') then begin
    Result:='Requires Windows 11 x64 with a single processor group and up to 64 logical CPUs.';exit;
  end;
  if CompareText(ExpandConstant('{app}\bin\ProcDoze.exe'),AppExe)<>0 then begin
    Result:='The default Program Files location is required.';exit;
  end;
  Existing:=RegKeyExists(HKLM64,ServiceKey);
  OriginalConfig:=RegValueExists(HKLM64,'Software\ProcDoze','Config');
  if Existing then begin
    RegQueryStringValue(HKLM64,ServiceKey,'ImagePath',Image);
    Legacy:=CompareText(Image,'"'+PreviousExe+'" --service')=0;
    if not AllowedService or (Legacy and not FileExists(PreviousExe)) or ((not Legacy) and not FileExists(AppExe)) then begin Result:='Check the existing ProcDoze installation.';exit;end;
    if GetPackedVersion(AppExe,OldVersion) then begin
      if ComparePackedVersion(OldVersion,PackVersionComponents(1,1,1,0))>0 then begin Result:='A newer version is installed.';exit;end;
    end;
    if Legacy and not LegacyTask then begin Result:='Unexpected legacy startup registration.';exit;end;
    if not RegQueryDWordValue(HKLM64,ServiceKey,'Start',OldStart) then begin Result:='Cannot read startup mode.';exit;end;
    WasRunning:=State=2;
    if Legacy then begin
      if FindWindowByWindowName('ProcDoze')<>0 then begin
        if IsWindowVisible(FindWindowByWindowName('ProcDoze')) then begin
          Result:='Close the ProcDoze dashboard before upgrading.';exit;
        end;
      end;
      if Task.State=4 then Task.Stop(0);
      Task.Enabled:=False;
    end else if not RunHidden(AppExe,'--close-tray') then begin
      Result:='Save or cancel pending edits and exit the ProcDoze tray first.';exit;
    end;
    if not StopService then begin
      if Legacy then Task.Enabled:=OldEnabled;
      Result:='Cannot stop the existing service.';exit;
    end;
    if (not Legacy) and not FileCopy(AppExe,ExpandConstant('{tmp}\previous.exe'),False) then begin
      if WasRunning then SC('start ProcDoze');
      if Legacy then Task.Enabled:=OldEnabled;
      Result:='Cannot back up the previous version.';exit;
    end;
  end;
  Prepared:=True;
end;
procedure StartCore;
var I: Integer;
begin
  if not RunHidden(AppExe,'--init') then RaiseException('Configuration is incompatible. Original settings were preserved.');
  if Legacy then begin
    if not SC('config ProcDoze binPath= "\"'+AppExe+'\" --service"') then RaiseException('Cannot update ProcDoze Core.');
    Switched:=True;

  end;
  if not Existing then begin
    if not SC('create ProcDoze binPath= "\"'+AppExe+'\" --service" start= auto DisplayName= "ProcDoze Core"') then RaiseException('Cannot register ProcDoze Core.');
    Created:=True;
  end;
  if not SC('start ProcDoze') then RaiseException('Cannot start ProcDoze Core.');
  for I:=1 to 16 do begin
    Sleep(250);
    if RunHidden(AppExe,'--ready') then begin
      if Existing and (OldStart<>2) and not WasRunning then StopService;
      exit;
    end;
  end;
  StopService;
  RaiseException('ProcDoze Core did not report ready.');
end;
procedure CurStepChanged(CurStep: TSetupStep);
var Scheduler,Folder: Variant;
begin
  if CurStep=ssPostInstall then begin
    if Legacy then begin
      Scheduler:=CreateOleObject('Schedule.Service');
      Scheduler.Connect();
      Folder:=Scheduler.GetFolder('\'); Folder.DeleteTask(OldTask,0);
    end;
    Completed:=True;
  end;
end;
procedure DeinitializeSetup;
begin
  if Prepared and not Completed then begin
    if (Existing or Created) and AllowedService then StopService;
    if Switched then SC('config ProcDoze binPath= "\"'+PreviousExe+'\" --service"');
    if Created then SC('delete ProcDoze');
    if not OriginalConfig then RegDeleteValue(HKLM64,'Software\ProcDoze','Config');
    if Existing then begin
      if not Legacy then FileCopy(ExpandConstant('{tmp}\previous.exe'),AppExe,False);
      if WasRunning then SC('start ProcDoze');
      if Legacy then begin Task.Enabled:=OldEnabled; if OldEnabled then Task.Run('');end;
    end;
  end;
end;
function InitializeUninstall: Boolean;
begin
  Result:=AllowedService;
end;
procedure CurUninstallStepChanged(CurUninstallStep:TUninstallStep);
begin
  if CurUninstallStep=usUninstall then begin
    if not AllowedService then RaiseException('Unexpected service location.');
    if FileExists(AppExe) and not RunHidden(AppExe,'--close-tray') then RaiseException('Close ProcDoze and retry.');
    if RegKeyExists(HKLM64,ServiceKey) then begin
      if not StopService then RaiseException('Cannot stop ProcDoze.');
      if not SC('delete ProcDoze') then RaiseException('Cannot remove service.');
    end;
  end;
end;
