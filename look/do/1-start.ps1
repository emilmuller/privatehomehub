. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'bob:123'; $env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--fresh','--friends','--pretend-weather','--data','D:\home1','--no-photo-search','--no-photo-reading' -RedirectStandardOutput D:\home1.txt -RedirectStandardError D:\home1-errors.txt
Wait 80
Get-Content D:\home1.txt -Tail 6
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app1.txt -RedirectStandardError D:\app1-errors.txt
Wait 3; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 25; Shot 1-start; Names "started"
Get-Content D:\app1.txt -Tail 8; Get-Content D:\app1-errors.txt -Tail 8
