. .\look\tools.ps1
function Keys($s) { $s.ToUpper().ToCharArray() | % { [Win]::Keys([int]$_); Wait 0.08 } }
$env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'; $env:HUB_GLASS = '1'
[Win]::Click(527, 540); Wait 1.5; Keys "2580"; Wait 5; Shot 34-c-alice; Names "alice"
$f = [Win]::Front(); "front $f"; if ($f[2] -ne 684) { [Win]::Keys(0x12, 0x73); Wait 1; Start-Process -FilePath .\target\debug\homehub.exe; Wait 3; [Win]::Click(1000, 170); Wait 0.5; $f = [Win]::Front(); "front $f" }
if ($f[2] -ne 684) { "no start window"; Names "now"; exit }
$x = $f[0] + 66; $y = $f[1] + 570
[Win]::Click($x, $y); Wait 1.5; Shot 34-d-account
[Win]::Click($x + 10, $y - 139); Wait 0.2; Shot 34-e-soon; Wait 2; Shot 34-f-locked; Names "locked"
$r = [Win]::Rect("Upcoming events"); [Win]::Right($r[0] + 250, $r[1] + 90); Wait 1; Shot 34-g-menu; [Win]::Keys(27); Wait 0.5
[Win]::Click($r[0] + 250, $r[1] + 90); Wait 1; Keys "2580"; Wait 0.2; Shot 34-h-coming; Wait 3; Shot 34-i-back; Names "back"
Start-Process -FilePath .\target\debug\homehub.exe -ArgumentList "--open", "settings:home-screen" -RedirectStandardOutput D:\app2.txt -RedirectStandardError D:\app2-errors.txt
Wait 4; Shot 34-j-settings; Names "settings"
Get-Content D:\app-.txt -Tail 4
