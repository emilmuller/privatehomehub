. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'bob:123'
Remove-Item -Recurse -Force D:\home, D:\appdata -ErrorAction SilentlyContinue
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--fresh','--pretend-weather','--data','D:\home','--no-photo-search','--no-photo-reading' -RedirectStandardOutput D:\home-.txt -RedirectStandardError D:\home--errors.txt
Wait 90
$env:HOMEHUB_APP_DATA = "D:\appdata"; $env:RUST_LOG = "info"; $env:HUB_GLASS = "1"
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 20; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 3; Shot 3-start; Names "started"
[Win]::Click(850, 142); Wait 1
[System.Windows.Forms.SendKeys]::SendWait("skills"); Wait 3; Shot 3-search
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 6; Shot 3-skills; Names "skills"
