$p = 'src/win32_window.rs'; $s = Get-Content -Raw $p
$a = "        WM_NCACTIVATE => DefWindowProcW(hwnd, msg, w_param, -1),`n        WM_NCPAINT | WM_NCUAHDRAWCAPTION | WM_NCUAHDRAWFRAME => 0,`n"
$s = $s.Replace("`r`n", "`n"); if (!$s.Contains($a)) { throw 'no encontré el arreglo' }
"#### CON el arreglo"; cargo test -- --include-ignored the_real_window 2>&1 | Select-String 'test win32|marco|panicked|test result'
[IO.File]::WriteAllText("$PWD\$p", $s.Replace($a, ''))
"#### SIN el arreglo"; cargo test -- --include-ignored the_real_window 2>&1 | Select-String 'test win32|marco|panicked|test result'
exit 0
