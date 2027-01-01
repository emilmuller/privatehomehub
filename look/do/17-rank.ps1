. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'bob:123'; $env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app1d.txt -RedirectStandardError D:\app1d-errors.txt
Wait 3; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 15
[Win]::Click(1268, 372); Wait 5; [Win]::Click(140, 392); Wait 1; [System.Windows.Forms.SendKeys]::SendWait("rank"); Wait 2; [Win]::Click(100, 435); Wait 3; Shot 17-rank
[Win]::Down(281, 527); [Win]::Glide(281, 527, 281, 480, 20); [Win]::Glide(281, 480, 281, 462, 10); Wait 0.5; Shot 17-dragging
[Win]::Up(); Wait 1.5; Shot 17-dragged; Names "settings"
