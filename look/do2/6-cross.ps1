. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = "alice:123"; $env:HOMEHUB_APP_DATA = "D:\appdata"; $env:RUST_LOG = "info"; $env:HUB_GLASS = "1"
$t = "Test copy: Private Home Hub"
function Start($n) { $r = [Win]::Rect($t); if ($r) { "$n start window at $($r -join ",")" } else { "$n no start window" }; ,$r }
function Again() { Start-Process -FilePath .\target\debug\homehub.exe; Wait 2.5 }
[Win]::Keys(0x5B, 0x44); Wait 2
$w = [Win]::Rect("Test copy: Needs attention"); "widget $($w -join ',')"
[Win]::Move($w[0] + 150, $w[1] + 66); Wait 0.8; [Win]::Move($w[0] + 152, $w[1] + 66); Wait 1; Shot 6-row 95
[Win]::Move($w[0] + 150, $w[1] + 118); Wait 1; Shot 6-second 95
[Win]::Move($w[0] + 323, $w[1] + 118); Wait 2.5; Shot 6-cross 95
[Win]::Click($w[0] + 323, $w[1] + 118); Wait 1.2; Shot 6-dismissed 95
[Win]::Click($w[0] + 310, $w[1] + 23); Wait 1.5; Shot 6-undone 95
Names "after"
