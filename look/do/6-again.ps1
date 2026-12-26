. .\look\tools.ps1
. .\look\tree.ps1
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null } catch { "$_" }
Wait 2
(New-Object -ComObject Shell.Application).MinimizeAll()
Wait 1
"remote: " + [System.Windows.Forms.SystemInformation]::TerminalServerSession
[Tree]::Desktop()
Shot 2-before
Begin snowy-church
for ($n = 0; $n -lt 40; $n++) { Wait 0.25; if ([Tree]::Desktop() -match 'HomeHubWallpaper\] 1920') { break } }
"there after $n"
Wait 0.3; Shot 2-comes
Wait 2; Shot 2-there-a 90
Wait 0.4; Shot 2-there-b 90
[Tree]::Desktop()
Load 5
[Win]::Right(1100, 500); Wait 1; Shot 2-menu
[Win]::Keys(27); Wait 0.5
Say moon; Wait 0.2
for ($n = 0; $n -lt 12; $n++) { Wait 0.3; if ($n % 3 -eq 1) { Shot "2-moon-$n" 70 } }
[Tree]::Desktop()
Say "behind look\$env:LOOK_OUT"; Wait 2
End
Wait 0.5
Shot 2-after
[Tree]::Desktop()
"--- with a window over it, and the screen in another size"
Begin snowy-church
Wait 4
$n = Start-Process notepad -PassThru -WindowStyle Maximized; Wait 3
Load 5
Shot 2-covered 60
Stop-Process -Id $n.Id; Wait 2
Load 5
try { Set-DisplayResolution -Width 1280 -Height 800 -Force | Out-Null } catch { "$_" }
Wait 3; Shot 2-small; [Tree]::Desktop()
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null } catch { "$_" }
Wait 3; Shot 2-large; [Tree]::Desktop()
End
