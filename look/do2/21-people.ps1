. .\look\tools.ps1
$env:HOMEHUB_APP_DATA = 'D:\appdata'
Start-Process -FilePath .\target\debug\homehub.exe; Wait 4
$f = [Win]::Front(); "front $f"
[Win]::Click($f[0] + 78, $f[1] + 710); Wait 1.5; Shot 21-a-account; Names "account"
