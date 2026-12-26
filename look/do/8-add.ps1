. .\look\tools.ps1
$env:HOMEHUB_APP_DATA = 'D:\appdata'
Start-Process -FilePath .\target\debug\homehub.exe; Wait 4
$f = [Win]::Front(); "front $f"; Shot 8-a-start
[Win]::Click($f[0] + 166, $f[1] + 652); Wait 0.3; Shot 8-b-adding; Wait 2; Shot 8-c-added; Names "added"
[Win]::Click($f[0] + 78, $f[1] + 696); Wait 1.5; Shot 8-d-account; Names "account"
[Win]::Keys(0x1B); Wait 1; Names "esc"; Shot 8-e-esc
