New-Item -ItemType Directory -Force run, vieja | Out-Null; Copy-Item target\release\umbral-iphone.exe, stub\fairplay.dll, dist_ffmpeg\ffmpeg.exe run\
python .github/diag/mdns.py "$PWD\run\umbral-iphone.exe"
Invoke-WebRequest https://github.com/codezxmax/umbral-iphone/releases/latest/download/Umbral-iPhone-Windows-x64.zip -OutFile vieja.zip; Expand-Archive vieja.zip vieja -Force; Copy-Item stub\fairplay.dll, dist_ffmpeg\ffmpeg.exe vieja\ -Force
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type 'using System; using System.Runtime.InteropServices; public class V { [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l); [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int g, uint f); [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); }'
[V]::SetProcessDPIAware() | Out-Null
Get-Process | Where-Object ProcessName -eq 'PickerHost' | Stop-Process -Force -ErrorAction SilentlyContinue
$bg = New-Object Windows.Forms.Form; $bg.FormBorderStyle = 'None'; $bg.BackColor = 'White'; $bg.StartPosition = 'Manual'; $bg.Location = '0,0'; $bg.Size = '700,760'; $bg.Show(); [Windows.Forms.Application]::DoEvents()
foreach ($v in 'vieja', 'run') {
  $a = Start-Process "$PWD\$v\umbral-iphone.exe" -PassThru; Start-Sleep 3; $a.Refresh(); $h = $a.MainWindowHandle
  [V]::SetWindowPos($h, -1, 30, 20, 0, 0, 1) | Out-Null; foreach ($w in 0, 1, 0, 1) { [V]::SendMessage($h, 0x86, $w, 0) | Out-Null }; Start-Sleep -Milliseconds 600
  $b = New-Object Drawing.Bitmap 420, 700; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0, 0, 0, 0, $b.Size)
  "$v borde izq: " + ((24..44 | ForEach-Object { $c = $b.GetPixel($_, 600); '{0:x2}{1:x2}{2:x2}' -f $c.R, $c.G, $c.B }) -join ' ')
  $m = New-Object IO.MemoryStream; $b.Save($m, [Drawing.Imaging.ImageFormat]::Png); $t = [Convert]::ToBase64String($m.ToArray()); for ($i=0; $i -lt $t.Length; $i+=4000) { "B64 app-$v " + $t.Substring($i, [Math]::Min(4000, $t.Length-$i)) }
  Invoke-RestMethod 'http://127.0.0.1:7200/api/cmd?close=1' | Out-Null; $a.WaitForExit(8000) | Out-Null
}
exit 0
