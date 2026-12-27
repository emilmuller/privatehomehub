. .\look\tools.ps1
Stop-Process -Name homehub, homehub-test-home, postgres -Force -ErrorAction SilentlyContinue; Wait 3
$env:HOMEHUB_SIGN_IN = 'bob:123'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--pretend-weather','--data','D:\home','--no-photo-search','--no-photo-reading' -RedirectStandardOutput D:\home-.txt -RedirectStandardError D:\home--errors.txt
Wait 45; Get-Content D:\home-.txt -Tail 5; Get-Content D:\home--errors.txt -Tail 3
$env:HOMEHUB_APP_DATA = "D:\appdata"; $env:RUST_LOG = "info"; $env:HUB_GLASS = "1"
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 20; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 2; Shot 6-start; Names "started"
[Win]::Click(850, 127); Wait 1
[System.Windows.Forms.SendKeys]::SendWait("wiki"); Wait 3
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 5; Shot 6-wiki; Names "wiki"
[Win]::Click(92, 416); Wait 3; Shot 6-instructions
