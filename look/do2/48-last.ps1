. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'; $env:HUB_GLASS = '1'
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 16; Shot 48-a-start; Names "start"
[Win]::Click(300, 1040); Wait 1; Names "clicked beside"
Start-Process -FilePath .\target\debug\homehub.exe; Wait 3; Shot 48-b-again; Names "opened again"
Get-Content D:\app-.txt -Tail 5
