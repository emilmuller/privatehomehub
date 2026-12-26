. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = "alice:123"; $env:HOMEHUB_APP_DATA = "D:\appdata"; $env:RUST_LOG = "info"; $env:HUB_GLASS = "1"
$t = "Test copy: Private Home Hub"
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 3; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 22; Shot 2-start; Names "started"
$r = [Win]::Rect($t); "rect $($r -join ',')"
# The first two offers: the wall and shopping
[Win]::Click($r[0] + 168, $r[1] + 651); Wait 2; [Win]::Click($r[0] + 376, $r[1] + 651); Wait 3; Shot 2-added; Names "added"
Get-Content D:\app-.txt -Tail 8
