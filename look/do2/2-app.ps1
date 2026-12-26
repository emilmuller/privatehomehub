. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput look\out2\app.txt -RedirectStandardError look\out2\app-errors.txt
Wait 4; Shot 2-a; Wait 6; Shot 2-b; Wait 15; Shot 2-c
[Win]::List()
Get-Content look\out2\home.txt -Tail 5
