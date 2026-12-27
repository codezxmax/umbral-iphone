; Instalador oficial de Umbral iPhone (Inno Setup)
; Copyright (c) 2026 codezxmax — MIT License

#define MyAppName "Umbral iPhone"
; La versión se lee de Cargo.toml: la app y el instalador siempre dicen la misma
#define MyAppVersion ReadIni(AddBackslash(SourcePath) + "..\Cargo.toml", "package", "version", "")
#if MyAppVersion == ""
  #error No se pudo leer la version de Cargo.toml
#endif
#define MyAppPublisher "codezxmax"
#define MyAppURL "https://github.com/codezxmax/umbral-iphone"
#define MyAppExeName "umbral-iphone.exe"

; ffmpeg.exe mínimo para el sonido: lo genera installer/ffmpeg/build.sh (ver también ffmpeg.yml)
#if FileExists(AddBackslash(SourcePath) + "..\dist_ffmpeg\ffmpeg.exe")
  #define WithFFmpeg
#else
  #pragma warning "Falta dist_ffmpeg\ffmpeg.exe: el instalador saldra sin sonido"
#endif

; Instalador completo para tus propios equipos: deja tu fairplay.dll en la raíz del proyecto antes de
; compilar. El público nunca la lleva: Git la ignora, porque contiene código de terceros.
#if FileExists(AddBackslash(SourcePath) + "..\fairplay.dll")
  #define WithFairPlay
#endif

[Setup]
AppId={{8D6E4A21-9B14-4C7A-9F3B-2E5A8B7C1D42}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}/releases/latest
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
LicenseFile=..\LICENSE
OutputDir=..\dist_setup
OutputBaseFilename=Umbral-iPhone-Setup
SetupIconFile=..\assets\umbral.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin

[Languages]
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "portuguese"; MessagesFile: "compiler:Languages\Portuguese.isl"
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"
Name: "italian"; MessagesFile: "compiler:Languages\Italian.isl"
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"

[CustomMessages]
spanish.FirewallTask=Permitir AirPlay en el Firewall de Windows (mDNS, TCP 7000/7100, UDP 7011/7012)
spanish.FirewallGroup=Red / Wi-Fi
spanish.FairPlayTitle=Tu fairplay.dll
spanish.FairPlaySubtitle=Es lo que permite recibir la pantalla del iPhone
spanish.FairPlayText=Umbral iPhone la necesita para conectar con el iPhone. No viene incluida porque contiene código de terceros.%n%nElige tu archivo, o deja el campo vacío: la app te lo pedirá al abrirse.
spanish.FairPlayMissing=Ese archivo no existe:
english.FirewallTask=Allow AirPlay through Windows Firewall (mDNS, TCP 7000/7100, UDP 7011/7012)
english.FirewallGroup=Network / Wi-Fi
english.FairPlayTitle=Your fairplay.dll
english.FairPlaySubtitle=It is what lets this PC receive the iPhone screen
english.FairPlayText=Umbral iPhone needs it to connect to the iPhone. It is not included because it contains third-party code.%n%nChoose your file, or leave the field empty: the app will ask for it when it opens.
english.FairPlayMissing=That file does not exist:
portuguese.FirewallTask=Permitir o AirPlay no Firewall do Windows (mDNS, TCP 7000/7100, UDP 7011/7012)
portuguese.FirewallGroup=Rede / Wi-Fi
portuguese.FairPlayTitle=Sua fairplay.dll
portuguese.FairPlaySubtitle=É o que permite receber a tela do iPhone
portuguese.FairPlayText=O Umbral iPhone precisa dela para conectar ao iPhone. Não vem incluída porque contém código de terceiros.%n%nEscolha seu arquivo ou deixe o campo vazio: o app vai pedir ao abrir.
portuguese.FairPlayMissing=Esse arquivo não existe:
french.FirewallTask=Autoriser AirPlay dans le pare-feu Windows (mDNS, TCP 7000/7100, UDP 7011/7012)
french.FirewallGroup=Réseau / Wi-Fi
french.FairPlayTitle=Votre fairplay.dll
french.FairPlaySubtitle=Elle permet de recevoir l'écran de l'iPhone
french.FairPlayText=Umbral iPhone en a besoin pour se connecter à l'iPhone. Elle n'est pas incluse car elle contient du code tiers.%n%nChoisissez votre fichier ou laissez le champ vide : l'application le demandera à l'ouverture.
french.FairPlayMissing=Ce fichier n'existe pas :
german.FirewallTask=AirPlay in der Windows-Firewall zulassen (mDNS, TCP 7000/7100, UDP 7011/7012)
german.FirewallGroup=Netzwerk / WLAN
german.FairPlayTitle=Deine fairplay.dll
german.FairPlaySubtitle=Damit kann dieser PC den iPhone-Bildschirm empfangen
german.FairPlayText=Umbral iPhone braucht sie für die Verbindung zum iPhone. Sie ist nicht enthalten, weil sie Code von Dritten enthält.%n%nWähle deine Datei oder lass das Feld leer: Die App fragt beim Öffnen danach.
german.FairPlayMissing=Diese Datei existiert nicht:
italian.FirewallTask=Consenti AirPlay nel firewall di Windows (mDNS, TCP 7000/7100, UDP 7011/7012)
italian.FirewallGroup=Rete / Wi-Fi
italian.FairPlayTitle=La tua fairplay.dll
italian.FairPlaySubtitle=È ciò che permette di ricevere lo schermo dell'iPhone
italian.FairPlayText=Umbral iPhone ne ha bisogno per connettersi all'iPhone. Non è inclusa perché contiene codice di terzi.%n%nScegli il file oppure lascia vuoto il campo: l'app lo chiederà all'apertura.
italian.FairPlayMissing=Questo file non esiste:
japanese.FirewallTask=Windows ファイアウォールで AirPlay を許可する (mDNS, TCP 7000/7100, UDP 7011/7012)
japanese.FirewallGroup=ネットワーク / Wi-Fi
japanese.FairPlayTitle=fairplay.dll
japanese.FairPlaySubtitle=iPhone の画面を受信するために必要なファイル
japanese.FairPlayText=Umbral iPhone が iPhone と接続するために必要です。第三者のコードを含むため、同梱していません。%n%nファイルを選択してください。空欄のままでも、アプリの起動時に選択できます。
japanese.FairPlayMissing=ファイルが見つかりません:

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "firewall"; Description: "{cm:FirewallTask}"; GroupDescription: "{cm:FirewallGroup}"

[Files]
Source: "..\target\release\umbral-iphone.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\API.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\fairplay_abi.h"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
#ifdef WithFFmpeg
Source: "..\dist_ffmpeg\ffmpeg.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist_ffmpeg\ffmpeg-LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
#endif
#ifdef WithFairPlay
Source: "..\fairplay.dll"; DestDir: "{app}"; Flags: ignoreversion
#endif

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\API Docs"; Filename: "{app}\API.md"
Name: "{group}\{cm:UninstallProgram,{#MyAppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
; Firewall: primero se quita todo lo que haya de este programa. Windows le crea reglas de bloqueo cuando
; abre puertos sin permiso, y un bloqueo gana a cualquier permiso: el iPhone conectaría sin fin.
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=all dir=in program=""{app}\{#MyAppExeName}"""; Flags: runhidden; Tasks: firewall
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall add rule name=""{#MyAppName}"" dir=in action=allow program=""{app}\{#MyAppExeName}"" enable=yes profile=any"; Flags: runhidden; Tasks: firewall
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=all dir=in program=""{app}\{#MyAppExeName}"""; Flags: runhidden; RunOnceId: "RemoveFirewallRule"

[UninstallDelete]
Type: files; Name: "{app}\fairplay.dll"

[Code]
var
  FairPlayPage: TInputFileWizardPage;

{ En una actualización no se vuelve a pedir: ya está junto a la app o entre los datos del usuario. }
function HasFairPlay: Boolean;
begin
#ifdef WithFairPlay
  Result := True;
#else
  Result := FileExists(AddBackslash(WizardDirValue) + 'fairplay.dll')
    or FileExists(ExpandConstant('{userappdata}\{#MyAppName}\fairplay.dll'));
#endif
end;

procedure InitializeWizard;
var
  Found: String;
begin
  FairPlayPage := CreateInputFilePage(wpSelectTasks, CustomMessage('FairPlayTitle'),
    CustomMessage('FairPlaySubtitle'), CustomMessage('FairPlayText'));
  FairPlayPage.Add('fairplay.dll:', 'fairplay.dll|*.dll', '.dll');

  { Sin nadie mirando (instalación silenciosa) solo vale la que se indique con /FAIRPLAY="ruta". }
  Found := ExpandConstant('{param:FAIRPLAY}');
  if (Found = '') and not WizardSilent then
    Found := ExpandConstant('{src}\fairplay.dll');
  if FileExists(Found) then
    FairPlayPage.Values[0] := Found;
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := (PageID = FairPlayPage.ID) and HasFairPlay;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  Chosen: String;
begin
  Result := True;
  if CurPageID = FairPlayPage.ID then
  begin
    Chosen := FairPlayPage.Values[0];
    if (Chosen <> '') and not FileExists(Chosen) then
    begin
      MsgBox(CustomMessage('FairPlayMissing') + #13#10 + Chosen, mbError, MB_OK);
      Result := False;
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and (FairPlayPage.Values[0] <> '') and not HasFairPlay then
    FileCopy(FairPlayPage.Values[0], ExpandConstant('{app}\fairplay.dll'), False);
end;
