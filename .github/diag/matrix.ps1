$ErrorActionPreference = 'Continue'
docker pull -q mcr.microsoft.com/windows/nanoserver:ltsc2025 | Out-Null
New-Item -ItemType Directory -Force run | Out-Null; Copy-Item target\release\umbral-iphone.exe, stub\fairplay.dll, dist_ffmpeg\ffmpeg.exe run\
$exe = "$PWD\run\umbral-iphone.exe"
$ip = (Get-NetIPAddress -AddressFamily IPv4 | Where-Object InterfaceAlias -like '*nat*' | Select-Object -First 1).IPAddress
function Phone { (docker run --rm mcr.microsoft.com/windows/nanoserver:ltsc2025 cmd /c "curl.exe -s -m 4 http://${ip}:7000/info" 2>&1 | Out-String).Contains('bplist00') }
function Rule($action, $prof, $proto = 'any') { netsh advfirewall firewall add rule name=prueba dir=in action=$action program="$exe" profile=$prof protocol=$proto | Out-Null }
function Case([string]$label, [scriptblock]$prepare) {
  netsh advfirewall firewall delete rule name=all dir=in program="$exe" | Out-Null
  & $prepare
  $a = Start-Process $exe -PassThru; Start-Sleep 3
  $says = (Invoke-RestMethod http://127.0.0.1:7200/api/status).problem; $enters = Phone
  $rules = @(Get-NetFirewallApplicationFilter | Where-Object Program -eq $exe | Get-NetFirewallRule | ForEach-Object { "$($_.Action)/$($_.Profile)" }) -join ' '
  $verdict = if (($says -eq 'firewall') -eq !$enters) { 'COINCIDE' } else { 'NO COINCIDE' }
  "CASO $verdict | $label | la app dice: $(if ($says) { $says } else { 'todo bien' }) | el iPhone entra: $enters | reglas: $rules"
  Invoke-RestMethod 'http://127.0.0.1:7200/api/cmd?close=1' | Out-Null; $a.WaitForExit(8000) | Out-Null
  Get-Process PickerHost -ErrorAction SilentlyContinue | Stop-Process -Force
}
Case 'como viene el equipo, sin reglas' { }
Set-NetFirewallProfile -All -Enabled True -DefaultInboundAction Block -NotifyOnListen False
Case 'sin reglas, sin avisos' { }
Case 'permiso total' { Rule allow any }
Case 'permiso total + bloqueo' { Rule allow any; Rule block public tcp }
Case 'permiso solo privada, sin avisos (red publica)' { Rule allow 'private,domain' }
Case 'permiso solo TCP' { Rule allow any tcp }
Case 'permiso solo del puerto 7000, sin programa' { netsh advfirewall firewall add rule name=prueba7000 dir=in action=allow protocol=tcp localport=7000 | Out-Null }
netsh advfirewall firewall delete rule name=prueba7000 | Out-Null
Set-NetFirewallProfile -All -NotifyOnListen True
Case 'sin reglas, con avisos' { }
Case 'permiso solo privada, con avisos: los primeros instaladores' { Rule allow 'private,domain' }
Set-NetFirewallProfile -All -AllowInboundRules False
Case 'bloquear todo lo entrante' { Rule allow any }
Set-NetFirewallProfile -All -AllowInboundRules True -Enabled False
Case 'Firewall apagado' { Rule block any }
Set-NetFirewallProfile -All -Enabled True
exit 0
