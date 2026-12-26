. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'; $env:HUB_GLASS = '1'
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 12; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Shot 38-a-start; Names "start"
foreach ($s in 'calendar', 'messages', 'photos', 'files', 'people', 'map', 'mail') { Start-Process -FilePath .\target\debug\homehub.exe -ArgumentList "--open", $s; Wait 1.5 }
Wait 2; Shot 38-b-many; Names "many"
[Win]::Keys(0x5B, 0x4D); Wait 2; Shot 38-c-minimized; Names "minimized"
Start-Process -FilePath .\target\debug\homehub.exe; Wait 3; Shot 38-d-start; Names "start window"
Get-Process homehub | Stop-Process; Wait 1
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
1..8 | % { Wait 1; Shot "38-e-$_"; "$_ $([Win]::Front())" }
Wait 5; Shot 38-f-end; Names "again"
Get-Content D:\app-.txt -Tail 12
