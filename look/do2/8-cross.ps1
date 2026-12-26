. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = "alice:123"; $env:HOMEHUB_APP_DATA = "D:\appdata"; $env:RUST_LOG = "info"; $env:HUB_GLASS = "1"
$t = "Test copy: Private Home Hub"
function Again() { Start-Process -FilePath .\target\debug\homehub.exe; Wait 2.5 }
$w = [Win]::Rect("Needs attention"); "widget $($w -join ',')"
[Win]::Move($w[0] + 200, $w[1] + 74); Wait 0.5; [Win]::Move($w[0] + 202, $w[1] + 74); Wait 1; Shot 8-row 95
[Win]::Move($w[0] + 200, $w[1] + 127); Wait 1; Shot 8-second 95
[Win]::Move($w[0] + 248, $w[1] + 127); Wait 2; Shot 8-cross 95
[Win]::Click($w[0] + 248, $w[1] + 127); Wait 1.2; Shot 8-dismissed 95
[Win]::Click($w[0] + 326, $w[1] + 32); Wait 1.5; Shot 8-undone 95
