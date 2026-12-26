. .\look\tools.ps1
$env:HOMEHUB_APP_DATA = 'D:\appdata'
Start-Process -FilePath .\target\debug\homehub.exe; Wait 4; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS')
$f = [Win]::Front(); "front $f"; Shot 12-a
$x = $f[0] + 66; $y = $f[1] + 570
[Win]::Click($x, $y); Wait 1.5; Shot 12-b-account; Names "account"
[Win]::Click($x + 10, $y - 77); Wait 2; Shot 12-c-switch; Names "switch"
