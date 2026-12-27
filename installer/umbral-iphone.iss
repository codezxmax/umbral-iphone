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
english.FirewallTask=Allow AirPlay through Windows Firewall (mDNS, TCP 7000/7100, UDP 7011/7012)
english.FirewallGroup=Network / Wi-Fi
portuguese.FirewallTask=Permitir o AirPlay no Firewall do Windows (mDNS, TCP 7000/7100, UDP 7011/7012)
portuguese.FirewallGroup=Rede / Wi-Fi
french.FirewallTask=Autoriser AirPlay dans le pare-feu Windows (mDNS, TCP 7000/7100, UDP 7011/7012)
french.FirewallGroup=Réseau / Wi-Fi
german.FirewallTask=AirPlay in der Windows-Firewall zulassen (mDNS, TCP 7000/7100, UDP 7011/7012)
german.FirewallGroup=Netzwerk / WLAN
italian.FirewallTask=Consenti AirPlay nel firewall di Windows (mDNS, TCP 7000/7100, UDP 7011/7012)
italian.FirewallGroup=Rete / Wi-Fi
japanese.FirewallTask=Windows ファイアウォールで AirPlay を許可する (mDNS, TCP 7000/7100, UDP 7011/7012)
japanese.FirewallGroup=ネットワーク / Wi-Fi

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "firewall"; Description: "{cm:FirewallTask}"; GroupDescription: "{cm:FirewallGroup}"

[Files]
Source: "..\target\release\umbral-iphone.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\API.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\fairplay_abi.h"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\API Docs"; Filename: "{app}\API.md"
Name: "{group}\{cm:UninstallProgram,{#MyAppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
; Configurar reglas de Firewall automáticamente si el usuario dejó marcada la opción
Filename: "netsh"; Parameters: "advfirewall firewall delete rule name=""Umbral iPhone"""; Flags: runhidden; Tasks: firewall
Filename: "netsh"; Parameters: "advfirewall firewall add rule name=""Umbral iPhone"" dir=in action=allow program=""{app}\{#MyAppExeName}"" enable=yes profile=any"; Flags: runhidden; Tasks: firewall
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "netsh"; Parameters: "advfirewall firewall delete rule name=""Umbral iPhone"""; Flags: runhidden; RunOnceId: "RemoveFirewallRule"
