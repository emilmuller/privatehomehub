. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'; $env:HUB_GLASS = '1'
Get-Process SystemPropertiesPerformance, SystemPropertiesAdvanced, rundll32 -ErrorAction SilentlyContinue | Stop-Process
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 12; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Shot 16-a
$f = [Win]::Front(); "front $f"; $x = $f[0] + 66; $y = $f[1] + 570
[Win]::Click($x, $y); Wait 1.5; Shot 16-b-account; Names "account"
[Win]::Click($x + 10, $y - 77); Wait 2.5; Shot 16-c-share; Names "share"
