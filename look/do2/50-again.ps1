. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'; $env:HUB_GLASS = '1'
Names "before"
Start-Process -FilePath .\target\debug\homehub.exe -ArgumentList "--again" -RedirectStandardOutput D:\app3.txt -RedirectStandardError D:\app3-errors.txt
Wait 16; Shot 50-again; Names "after an update"
Get-Content D:\app3.txt -Tail 5
