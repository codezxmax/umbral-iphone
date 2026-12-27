$ErrorActionPreference = 'Continue'
$Exe = 'C:\Program Files\Umbral iPhone\umbral-iphone.exe'
New-Item -ItemType Directory -Force diag-out | Out-Null
function Install-Published {
  $setup = "$env:RUNNER_TEMP\Umbral-iPhone-Setup.exe"
  if (!(Test-Path $setup)) { Invoke-WebRequest https://github.com/codezxmax/umbral-iphone/releases/latest/download/Umbral-iPhone-Setup.exe -OutFile $setup }
  $p = Start-Process $setup -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART' -PassThru -Wait
  "setup: codigo $($p.ExitCode), exe instalado: $(Test-Path $Exe)"
}
function Start-App([string]$path = $Exe) {
  $sw = [Diagnostics.Stopwatch]::StartNew()
  $script:App = Start-Process $path -PassThru
  $listen = $null
  while ($sw.ElapsedMilliseconds -lt 20000) {
    $c = [Net.Sockets.TcpClient]::new()
    try { $c.Connect('127.0.0.1', 7000); $listen = $sw.ElapsedMilliseconds; $c.Close(); break } catch { Start-Sleep -Milliseconds 5 }
  }
  "app: puerto 7000 atendiendo a los $listen ms"
}
function Stop-App { try { Invoke-RestMethod 'http://127.0.0.1:7200/api/cmd?close=1' -TimeoutSec 3 | Out-Null } catch {}; if ($script:App -and !$script:App.WaitForExit(6000)) { $script:App.Kill() } }
