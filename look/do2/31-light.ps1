. .\look\tools.ps1
function Keys($s) { $s.ToUpper().ToCharArray() | % { [Win]::Keys([int]$_); Wait 0.08 } }
$env:HOMEHUB_SIGN_IN = 'bob:123'; $env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'; $env:HUB_GLASS = '1'
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 12; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Shot 31-a-start
$f = [Win]::Front(); "front $f"; if ($f[2] -ne 684) { "no start window"; Names "now"; exit }
$x = $f[0] + 66; $y = $f[1] + 710
[Win]::Click($x, $y); Wait 1.5; Shot 31-b-account
[Win]::Click($x + 10, $y - 139); Wait 0.2; Shot 31-c-soon; Wait 2; Shot 31-d-locked; Names "locked"
$r = [Win]::Rect("For you"); [Win]::Right($r[0] + 180, $r[1] + 90); Wait 1; Shot 31-e-menu; [Win]::Keys(27); Wait 0.5
$m = Middle "Weather"; [Win]::Click($m[0], $m[1]); Wait 1; Keys "1470"; Wait 0.2; Shot 31-f-coming; Wait 3; Shot 31-g-back; Names "back"
Start-Process -FilePath .\target\debug\homehub.exe -ArgumentList "settings:home-screen" -RedirectStandardOutput D:\app2.txt -RedirectStandardError D:\app2-errors.txt
Wait 4; Shot 31-h-settings; Names "settings"
Get-Content D:\app-.txt -Tail 4
