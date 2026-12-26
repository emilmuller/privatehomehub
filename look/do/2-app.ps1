. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = "bob:123"; $env:HOMEHUB_APP_DATA = "D:\appdata"; $env:RUST_LOG = "info"
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 3; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 22; Shot 2-start; Names "started"
Get-Content D:\app-.txt -Tail 8
