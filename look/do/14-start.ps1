. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'bob:123'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--pretend-weather','--data','D:\home','--no-photo-search','--no-photo-reading' -RedirectStandardOutput D:\home2.txt -RedirectStandardError D:\home2-errors.txt
Wait 45; Get-Content D:\home2.txt -Tail 5; Get-Content D:\home2-errors.txt -Tail 3
$env:HOMEHUB_APP_DATA = "D:\appdata"; $env:RUST_LOG = "info"; $env:HUB_GLASS = "1"
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app2.txt -RedirectStandardError D:\app2-errors.txt
Wait 20; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 2; Shot 14-start; Names "started"
[Win]::Click(850, 127); Wait 1
[System.Windows.Forms.SendKeys]::SendWait("weekly"); Wait 4; Shot 14-find
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 5; Shot 14-weekly; Names "weekly"
