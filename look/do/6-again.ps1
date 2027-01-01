. .\look\tools.ps1
Add-Content C:\Windows\System32\drivers\etc\hosts "`r`n127.0.0.1 claude.example"
Get-Process homehub, homehub-test-home, postgres -ErrorAction SilentlyContinue | ? { $_.Path -notlike 'C:\Program Files*' } | Stop-Process -Force; Wait 4
Get-ChildItem D:\home1 -Recurse -Filter ai.json | % { [IO.File]::WriteAllText($_.FullName, [IO.File]::ReadAllText("$PWD\look\ai.json")) }
$env:HOMEHUB_SIGN_IN = 'bob:123'; $env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--friends','--pretend-weather','--data','D:\home1','--no-photo-search','--no-photo-reading' -RedirectStandardOutput D:\home1c.txt -RedirectStandardError D:\home1c-errors.txt
Wait 40
Get-Content D:\home1c.txt -Tail 4; Get-Content D:\home1c-errors.txt | Select-String "Asked|respond" | Select-Object -Last 4
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app1c.txt -RedirectStandardError D:\app1c-errors.txt
Wait 3; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 15
[Win]::Click(1268, 372); Wait 5; [Win]::Click(140, 392); Wait 1; [System.Windows.Forms.SendKeys]::SendWait("rank"); Wait 2; Shot 6-settings; Names "settings"
