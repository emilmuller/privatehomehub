. .\look\tools.ps1
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force } catch { "$_" }
Wait 2
"session $((Get-Process -Id $PID).SessionId)"; Get-Process explorer, dwm -ErrorAction SilentlyContinue | Format-Table Id, SessionId, ProcessName
[System.Windows.Forms.Screen]::AllScreens | Format-List
[Win]::List()
Shot 0-desktop
# 2
