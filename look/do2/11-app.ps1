. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'; $env:HUB_GLASS = '1'
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 12; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); [Win]::Keys(0x1B); Wait 1; Shot 11-a; Names "started"
$m = Middle "Weather"; [Win]::Right($m[0], $m[1]); Wait 1; Shot 11-b-menu; Names "menu"
[Win]::Keys(0x1B); Wait 1; Names "esc"; Shot 11-c-esc
[Win]::Right($m[0], $m[1]); Wait 1; Names "menu again"
[Win]::Click(300, 800); Wait 1; Names "beside"; Shot 11-d-beside
[Win]::Keys(0x5B, 0x44); Wait 2; [Win]::Right($m[0], $m[1]); Wait 1.5; Names "menu on the shown desktop"; Shot 11-e-shown
[Win]::Click(300, 800); Wait 1.5; Names "beside"; Shot 11-f-shown
[Win]::Right($m[0], $m[1]); Wait 1; [Win]::Click($m[0] + 40, $m[1] + 70); Wait 1.5; Names "large"; Shot 11-g-large
