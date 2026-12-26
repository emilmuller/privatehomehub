. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = "alice:123"; $env:HOMEHUB_APP_DATA = "D:\appdata"; $env:RUST_LOG = "info"; $env:HUB_GLASS = "1"
$t = "Test copy: Private Home Hub"
function Start($n) { $r = [Win]::Rect($t); if ($r) { "$n start window at $($r -join ",")" } else { "$n no start window" }; ,$r }
function Again() { Start-Process -FilePath .\target\debug\homehub.exe; Wait 2.5 }
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 3; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 22; Shot 2-start; Names "started"
$r = [Win]::Rect($t); "rect $($r -join ',')"
# Calendar: second app in the first row
[Win]::Click($r[0] + 162, $r[1] + 190); Wait 8; Shot 2-calendar; Names "calendar"
Again; Shot 2-again; Names "again"
[Win]::Click($r[0] + 58, $r[1] + 190); Wait 6; Shot 2-messages; Names "messages"
Get-Content D:\app-.txt -Tail 8
