. .\look\tools.ps1
"scale: $([Win]::Scale(2))"; Wait 5; Names "150%"; Shot 8-a-large
$m = Middle "Weather"; [Win]::Down($m[0], $m[1]); [Win]::Glide($m[0], $m[1], $m[0] - 300, $m[1] + 60, 30); Shot 8-b-dragging; [Win]::Up(); Wait 1; Shot 8-c-dropped; Names "dropped"
$env:HOMEHUB_APP_DATA = 'D:\appdata'
Start-Process -FilePath .\target\debug\homehub.exe; Wait 4; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Names "start at 150%"; Shot 8-e-start; [Win]::Keys(0x1B); Wait 1
"scale: $([Win]::Scale(0))"; Wait 5; Names "100%"; Shot 8-d-small
