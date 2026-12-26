. .\look\tools.ps1
Get-Process homehub -ErrorAction SilentlyContinue | Stop-Process -Force
$env:HOMEHUB_SIGN_IN = 'bob:123'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--pretend-weather','--data','D:\home2','--no-photo-search','--no-photo-reading' -RedirectStandardOutput D:\home-.txt -RedirectStandardError D:\home--errors.txt
foreach ($i in 1..80) { if ((Get-Content D:\home-.txt -Raw -ErrorAction SilentlyContinue) -match 'bob') { break }; Wait 2 }
"ready after $i"; Get-Content D:\home-.txt -Tail 8; Get-Content D:\home--errors.txt -Tail 4
$env:HOMEHUB_APP_DATA = "D:\appdata2"; $env:RUST_LOG = "info"; $env:HUB_GLASS = "1"
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 20; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 3; Shot 12-start
[Win]::Click(850, 142); Wait 1
[System.Windows.Forms.SendKeys]::SendWait("connectors"); Wait 3
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 6; Shot 12-page; Names "page"
