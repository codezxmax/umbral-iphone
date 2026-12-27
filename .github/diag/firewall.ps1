. $PSScriptRoot/common.ps1
"== perfiles"; Get-NetFirewallProfile | Format-Table Name,Enabled,DefaultInboundAction,NotifyOnListen,AllowInboundRules,AllowLocalFirewallRules -AutoSize | Out-String
"== adaptadores"; Get-NetIPAddress -AddressFamily IPv4 | Format-Table InterfaceAlias,IPAddress,PrefixLength,AddressState -AutoSize | Out-String
Get-NetConnectionProfile | Format-Table InterfaceAlias,NetworkCategory,Name -AutoSize | Out-String
Set-NetFirewallProfile -All -Enabled True -DefaultInboundAction Block -NotifyOnListen True
$gw = (Get-NetIPAddress -AddressFamily IPv4 | Where-Object InterfaceAlias -like '*nat*' | Select-Object -First 1).IPAddress
"IP del PC vista por el contenedor: $gw"
function Phone([string]$label) {
  $sw = [Diagnostics.Stopwatch]::StartNew()
  $o = docker run --rm mcr.microsoft.com/windows/nanoserver:ltsc2025 cmd /c "curl.exe -m 6 -s -o NUL -w `"http=%{http_code} conectar=%{time_connect}s total=%{time_total}s`" http://${gw}:7000/info & curl.exe -m 4 -s -o NUL -w `" | puerto 7100 conectar=%{time_connect}s`" telnet://${gw}:7100" 2>&1
  "IPHONE [$label] -> $o"
}
function Rules { Get-ItemProperty HKLM:\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules | ForEach-Object { $_.PSObject.Properties } | Where-Object { $_.Value -like '*umbral*' } | ForEach-Object { "   regla $($_.Name) = $($_.Value)" } }
function Ask-Windows([string]$path) {
  try { $m = New-Object -ComObject HNetCfg.FwMgr
    foreach ($pr in 6, 17) { $port = if ($pr -eq 6) { 7000 } else { 5353 }; $a = $null; $r = $null; $m.IsPortAllowed($path, 2, $port, '', $pr, [ref]$a, [ref]$r); "   IsPortAllowed proto=$pr puerto=$port permitido=$a restringido=$r" } } catch { "   IsPortAllowed: $_" }
}
"`n#### 1. Equipo limpio + Setup publicado"
Install-Published; Rules; Start-App; Ask-Windows $Exe; Phone 'setup en equipo limpio'; Stop-App
"`n#### 2. Bloqueo creado por Windows (aviso cerrado) y se reinstala"
foreach ($pr in 'TCP','UDP') { New-NetFirewallRule -DisplayName 'umbral-iphone.exe' -Direction Inbound -Program $Exe -Action Block -Profile Public -Protocol $pr | Out-Null }
Install-Published; Rules; Start-App; Ask-Windows $Exe; Phone 'reinstalado con bloqueo previo'; Stop-App
"`n#### 3. Quitar toda regla de ese programa y dejar solo el permiso"
netsh advfirewall firewall delete rule name=all program="$Exe"
netsh advfirewall firewall add rule name="Umbral iPhone" dir=in action=allow program="$Exe" enable=yes profile=any
Rules; Start-App; Ask-Windows $Exe; Phone 'reglas limpias'; Stop-App
"`n#### 4. Version portable en otra carpeta, sin regla"
$port = "$env:RUNNER_TEMP\portable"; New-Item -ItemType Directory -Force $port | Out-Null; Copy-Item $Exe $port; $pexe = "$port\umbral-iphone.exe"
Start-App $pexe; Start-Sleep 2; Rules; Ask-Windows $pexe; Phone 'portable sin regla'
$wins = Get-Process | Where-Object MainWindowTitle | ForEach-Object { "$($_.ProcessName): $($_.MainWindowTitle)" }; "ventanas abiertas: $($wins -join ' || ')"; Stop-App; Start-Sleep 1; "tras cerrar:"; Rules
exit 0
