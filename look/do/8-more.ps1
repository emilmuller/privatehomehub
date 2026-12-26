. .\look\tools.ps1
. .\look\tree.ps1
(New-Object -ComObject Shell.Application).MinimizeAll(); Wait 1
Begin snowy-church
for ($n = 0; $n -lt 60; $n++) { Wait 0.05; if ([Tree]::Desktop() -match 'HomeHubWallpaper\] 1\d+x\d+ at 0,0 style 54') { break } }
"there after $n"
Wait 0.35; Shot 3-fade; Wait 2; Shot 3-there
Say moon; for ($n = 0; $n -lt 8; $n++) { Wait 0.35; Shot "3-moon-$n" 60 }
Wait 2; [Tree]::Desktop()
Load 5
Say "behind look\$($env:LOOK_OUT.Replace('/', '\'))"; Wait 2
Say snowy-church; Wait 4
"--- covered"
$f = New-Object System.Windows.Forms.Form; $f.WindowState = 'Maximized'; $f.Text = 'In front'; $f.Show(); $f.Activate(); [System.Windows.Forms.Application]::DoEvents(); Wait 3; [System.Windows.Forms.Application]::DoEvents()
Shot 3-covered 50
Load 6
$f.Close(); Wait 2
Load 4
"--- full screen"
$f = New-Object System.Windows.Forms.Form; $f.FormBorderStyle = 'None'; $f.WindowState = 'Maximized'; $f.TopMost = $true; $f.Show(); $f.Activate(); [System.Windows.Forms.Application]::DoEvents(); Wait 3; [System.Windows.Forms.Application]::DoEvents()
Load 5; $f.Close(); Wait 2
"--- explorer again"
Stop-Process -Name explorer -Force; Wait 1; if (!(Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer }
Wait 9; [Tree]::Desktop(); Shot 3-explorer
Say still; Wait 3; Load 4
"--- another wallpaper of windows"
Add-Type 'using System.Runtime.InteropServices; public static class Paper { [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool SystemParametersInfo(int a, int b, string c, int d); }'
[Paper]::SystemParametersInfo(20, 0, "C:\Windows\Web\Wallpaper\Windows\img0.jpg", 3); Wait 6; [Tree]::Desktop(); Shot 3-other
End
Wait 1; Shot 3-after; [Tree]::Desktop()
