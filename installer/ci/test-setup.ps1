# Prueba el instalador en un Windows real, tal como llega a un PC donde la app ya estuvo bloqueada.
# Un contenedor hace de iPhone: es otra máquina, así que sus conexiones pasan por el Firewall.
#
# Uso: installer\ci\test-setup.ps1 <carpeta con fairplay.dll de prueba>
param([Parameter(Mandatory)][string]$StubDir)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false

$setup = 'dist_setup\Umbral-iPhone-Setup.exe'
$dir = "$env:ProgramFiles\Umbral iPhone"
$exe = "$dir\umbral-iphone.exe"
$image = 'mcr.microsoft.com/windows/nanoserver:ltsc2025'

function Assert($condition, [string]$what) {
  if (!$condition) { throw "FALLA: $what" }
  "OK     $what"
}

function Install([string[]]$extra) {
  $p = Start-Process $setup -ArgumentList (@('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART') + $extra) -PassThru -Wait
  if ($p.ExitCode -ne 0) { throw "El instalador terminó con código $($p.ExitCode)" }
}

function Get-Rules {
  @(Get-NetFirewallApplicationFilter -ErrorAction SilentlyContinue | Where-Object Program -eq $exe | Get-NetFirewallRule)
}

# ¿Le contesta la app a otra máquina?
function Test-FromPhone {
  $out = docker run --rm $image cmd /c "curl.exe -s -m 6 http://${hostIp}:7000/info" 2>&1 | Out-String
  $out.Contains('bplist00')
}

function Start-App {
  $script:app = Start-Process $exe -PassThru
  foreach ($i in 1..60) {
    try { Invoke-RestMethod http://127.0.0.1:7200/api/status -TimeoutSec 2 | Out-Null; return } catch { Start-Sleep -Milliseconds 100 }
  }
  throw 'La app instalada no arrancó'
}

# Espera a que la app informe ese problema (o ninguno, con $null)
function Wait-Problem($expected) {
  foreach ($i in 1..50) {
    $script:problem = (Invoke-RestMethod http://127.0.0.1:7200/api/status).problem
    if ($script:problem -eq $expected) { return $true }
    Start-Sleep -Milliseconds 100
  }
  Write-Host "       (la app informa: $($script:problem))"
  $false
}

function Stop-App {
  Invoke-RestMethod 'http://127.0.0.1:7200/api/cmd?close=1' | Out-Null
  if (!$script:app.WaitForExit(10000)) { $script:app.Kill(); throw 'La app no cerró en 10 s' }
}

# En los equipos de GitHub, Docker a veces tarda en arrancar o viene detenido
function Get-PhoneImage {
  foreach ($i in 1..60) {
    docker pull -q $image *> $null
    if ($LASTEXITCODE -eq 0) { return }
    Get-Service docker -ErrorAction SilentlyContinue | Where-Object Status -eq 'Stopped' | Start-Service -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 2
  }
  docker pull $image
  throw 'Docker no funciona en este equipo: sin él no hay quien haga de iPhone. Vuelve a ejecutar el trabajo.'
}

Get-PhoneImage
Set-NetFirewallProfile -All -Enabled True -DefaultInboundAction Block
$hostIp = (Get-NetIPAddress -AddressFamily IPv4 | Where-Object InterfaceAlias -like '*nat*' | Select-Object -First 1).IPAddress
if (!$hostIp) { throw 'No hay red de contenedores' }

# Lo que deja Windows cuando la app abrió sus puertos sin permiso. A veces guarda la ruta en minúsculas.
New-NetFirewallRule -DisplayName 'umbral-iphone.exe' -Direction Inbound -Action Block -Profile Public -Protocol TCP -Program $exe | Out-Null
New-NetFirewallRule -DisplayName 'umbral-iphone.exe' -Direction Inbound -Action Block -Profile Public -Protocol UDP -Program $exe.ToLower() | Out-Null

Install @("/FAIRPLAY=`"$StubDir\fairplay.dll`"")
Assert (Test-Path "$dir\ffmpeg.exe") 'trae ffmpeg.exe para el sonido'
Assert (Test-Path "$dir\ffmpeg-LICENSE.txt") 'y su licencia'
Assert (Test-Path "$dir\fairplay.dll") 'copia la fairplay.dll indicada'
$rules = Get-Rules
Assert ($rules.Count -eq 1 -and $rules[0].Action -eq 'Allow' -and $rules[0].Profile -eq 'Any') 'quita los bloqueos y deja solo el permiso'

Start-App
Assert (Wait-Problem $null) 'la app no ve ningún problema'
Assert (Test-FromPhone) 'el iPhone logra entrar desde otra máquina'
Stop-App

# Que la comprobación anterior de verdad detecte un bloqueo
New-NetFirewallRule -DisplayName 'umbral-iphone.exe' -Direction Inbound -Action Block -Profile Any -Program $exe | Out-Null
Start-App
Assert (Wait-Problem 'firewall') 'la app avisa si Windows la bloquea'
Assert (!(Test-FromPhone)) 'y es cierto: el iPhone no entra (así fallaba)'

# Lo que ejecuta el botón "Permitir en el Firewall", con la app abierta
$fix = Start-Process $exe -ArgumentList '--allow-firewall' -PassThru -Wait
Assert ($fix.ExitCode -eq 0 -and (Wait-Problem $null)) 'el botón de la app lo corrige sin reiniciarla'
Assert (Test-FromPhone) 'y el iPhone vuelve a entrar'
Stop-App
New-NetFirewallRule -DisplayName 'umbral-iphone.exe' -Direction Inbound -Action Block -Profile Any -Program $exe | Out-Null

# Actualizar encima: conserva fairplay.dll y vuelve a dejar pasar
Install @()
Assert (Test-Path "$dir\fairplay.dll") 'al actualizar conserva fairplay.dll'
Start-App
Assert (Test-FromPhone) 'al actualizar también corrige el Firewall'
Stop-App

$p = Start-Process "$dir\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -PassThru -Wait
foreach ($i in 1..50) { if (Test-Path $exe) { Start-Sleep -Milliseconds 100 } }
Assert (!(Test-Path $exe) -and !(Test-Path "$dir\fairplay.dll")) 'al desinstalar no deja archivos'
Assert ((Get-Rules).Count -eq 0) 'ni reglas del Firewall'
exit 0
