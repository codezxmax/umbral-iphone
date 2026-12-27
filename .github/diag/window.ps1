. $PSScriptRoot/common.ps1
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @"
using System; using System.Runtime.InteropServices;
public class U { [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r); [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); public struct R { public int l,t,r,b; } }
"@
[U]::SetProcessDPIAware() | Out-Null
function Shot([string]$name) {
  $r = New-Object U+R; [U]::GetWindowRect($script:App.MainWindowHandle, [ref]$r) | Out-Null
  $b = New-Object Drawing.Bitmap ($r.r - $r.l), ($r.b - $r.t); $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.l, $r.t, 0, 0, $b.Size); $b.Save("$PWD\diag-out\$name.png")
  $y = [int]($b.Height / 2); "$name $($b.Width)x$($b.Height) primer plano=$([U]::GetForegroundWindow() -eq $script:App.MainWindowHandle) borde izq: " + ((0..11 | ForEach-Object { $c = $b.GetPixel($_, $y); '{0:x2}{1:x2}{2:x2}' -f $c.R, $c.G, $c.B }) -join ' ')
}
foreach ($i in 1..3) { Start-App; Start-Sleep -Milliseconds 700; Stop-App }
Start-App; Start-Sleep 1; $script:App.Refresh(); Shot '1-recien-abierta'
$f = New-Object Windows.Forms.Form; $f.Text = 'otra'; $f.StartPosition = 'Manual'; $f.Location = '900,500'; $f.Size = '200,150'; $f.Show(); $f.Activate(); [Windows.Forms.Application]::DoEvents(); Start-Sleep 1; [Windows.Forms.Application]::DoEvents(); Shot '2-otra-ventana-activa'
[U]::SetForegroundWindow($script:App.MainWindowHandle) | Out-Null; Start-Sleep 1; [Windows.Forms.Application]::DoEvents(); Shot '3-vuelve-a-estar-activa'
$f.Close(); Stop-App; exit 0
