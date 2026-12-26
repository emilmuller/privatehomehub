. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = "alice:123"; $env:HOMEHUB_APP_DATA = "D:\appdata"; $env:RUST_LOG = "info"; $env:HUB_GLASS = "1"
$t = "Test copy: Private Home Hub"
function Again() { Start-Process -FilePath .\target\debug\homehub.exe; Wait 2.5 }
[Win]::Keys(0x5B, 0x44); Wait 1
Again
$r = [Win]::Rect($t); "before $($r -join ',')"
$x = $r[0] + 452; $y = $r[1] + 24
[Win]::Down($x, $y); [Win]::Glide($x, $y, $x - 400, $y + 60, 30); [Win]::Up(); Wait 1.5
$r = [Win]::Rect($t); "moved by the top $($r -join ',')"
$x = $r[0] + 400; $y = $r[1] + 135
[Win]::Down($x, $y); [Win]::Glide($x, $y, $x + 200, $y + 40, 20); [Win]::Up(); Wait 1.5; Shot 9-moved
$r = [Win]::Rect($t); "moved between the apps $($r -join ',')"
[Win]::Click($r[0] + $r[2] - 24, $r[1] + 26); Wait 1.5; "closed: $([Win]::Rect($t) -join ',')"
Again; $r = [Win]::Rect($t); "opened $($r -join ',')"
[Win]::Click($r[0] + 60, $r[1] + $r[3] - 32); Wait 1; Shot 9-account
[Win]::Keys(0x1B); Wait 0.5
[Win]::Click($r[0] + 162, $r[1] + 90); Wait 4; Shot 9-attention
Names "end"
