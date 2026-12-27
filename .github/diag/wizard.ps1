Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public class W { public delegate bool E(IntPtr h, IntPtr l); [DllImport("user32.dll")] public static extern bool EnumWindows(E e, IntPtr l); [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr p, E e, IntPtr l);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n); [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h); [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l); [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r); public struct R { public int l,t,r,b; }
 public static string T(IntPtr h){ var s=new StringBuilder(512); GetWindowText(h,s,512); return s.ToString(); } public static string C(IntPtr h){ var s=new StringBuilder(128); GetClassName(h,s,128); return s.ToString(); }
 public static IntPtr Top(string cls){ IntPtr f=IntPtr.Zero; EnumWindows((h,l)=>{ if(C(h)==cls && IsWindowVisible(h)){f=h;return false;} return true; },IntPtr.Zero); return f; }
 public static List<IntPtr> Kids(IntPtr p){ var k=new List<IntPtr>(); EnumChildWindows(p,(h,l)=>{ if(IsWindowVisible(h)) k.Add(h); return true; },IntPtr.Zero); return k; } }
"@
function Click($form, $pattern) { foreach ($k in [W]::Kids($form)) { if ([W]::T($k) -match $pattern) { [W]::PostMessage($k, 0xF5, 0, 0) | Out-Null; return $true } }; $false }
function Shot($form, $name) {
  $r = New-Object W+R; [W]::GetWindowRect($form, [ref]$r) | Out-Null; $b = New-Object Drawing.Bitmap ($r.r-$r.l), ($r.b-$r.t); $g = [Drawing.Graphics]::FromImage($b); $dc = $g.GetHdc(); [W]::PrintWindow($form, $dc, 2) | Out-Null; $g.ReleaseHdc($dc)
  $m = New-Object IO.MemoryStream; $b.Save($m, [Drawing.Imaging.ImageFormat]::Png); $t = [Convert]::ToBase64String($m.ToArray()); "PNG $name $($t.Length)"; for ($i=0; $i -lt $t.Length; $i+=4000) { "B64 $name " + $t.Substring($i, [Math]::Min(4000, $t.Length-$i)) }
}
function Walk($label, $lang, $withDll) {
  $d = "$env:RUNNER_TEMP\wiz-$label"; New-Item -ItemType Directory -Force $d | Out-Null; Copy-Item dist_setup\Umbral-iPhone-Setup.exe $d; if ($withDll) { Copy-Item stub\fairplay.dll $d }
  $p = Start-Process "$d\Umbral-iPhone-Setup.exe" -ArgumentList "/LANG=$lang" -PassThru; Start-Sleep 4; $f = [W]::Top('TWizardForm')
  foreach ($n in 1..8) {
    $texts = ([W]::Kids($f) | ForEach-Object { [W]::T($_) } | Where-Object { $_ }) -join ' | '
    if ($texts -match 'fairplay\.dll:|Umbral iPhone la necesita|needs it to connect') { "PAGINA $label $n -> $($texts.Substring(0, [Math]::Min(300, $texts.Length)))"; Shot $f $label; break }
    Click $f '(?i)^&?acepto|I &accept|ich stimme|akzept' | Out-Null; Start-Sleep -Milliseconds 300; Click $f '(?i)^&?(siguiente|next|weiter|次へ)' | Out-Null; Start-Sleep -Milliseconds 700
  }
  Get-Process | Where-Object ProcessName -like 'Umbral-iPhone-Setup*' | Stop-Process -Force; Start-Sleep 1
}
Walk 'es' 'spanish' $true; Walk 'de' 'german' $false; Walk 'ja' 'japanese' $true
exit 0
