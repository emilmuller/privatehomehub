. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = "alice:123"; $env:HOMEHUB_APP_DATA = "D:\appdata"; $env:RUST_LOG = "info"; $env:HUB_GLASS = "1"
$t = "Test copy: Private Home Hub"
function Start($n) { $r = [Win]::Rect($t); if ($r) { "$n start window at $($r -join ",")" } else { "$n no start window" }; ,$r }
function Again() { Start-Process -FilePath .\target\debug\homehub.exe; Wait 2.5 }
Again
$r = [Win]::Rect($t); "before $($r -join ',')"
$x = $r[0] + $r[2] - 112; $y = $r[1] + 26
[Win]::Down($x, $y); [Win]::Glide($x, $y, $x - 400, $y + 60, 30); [Win]::Up(); Wait 1.5; Shot 4-moved
$r = [Win]::Rect($t); "moved $($r -join ',')"
[Win]::Click($r[0] + $r[2] - 70, $r[1] + 26); Wait 1.5; Shot 4-minimized; Names "minimized"
Again; Shot 4-restored; Names "restored"
[System.Windows.Forms.SendKeys]::SendWait("dentist"); Wait 2.5; Shot 4-typed
[System.Windows.Forms.SendKeys]::SendWait("{ESC}"); Wait 1; Shot 4-esc
[System.Windows.Forms.SendKeys]::SendWait("{ESC}"); Wait 1; Names "closed"
Again; Shot 4-open; $r = [Win]::Rect($t); "opened $($r -join ',')"
[Win]::Click($r[0] + $r[2] - 24, $r[1] + 26); Wait 2; Shot 4-closed; Names "closed with its button"
