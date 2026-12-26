. .\look\tools.ps1
function Keys($s) { $s.ToUpper().ToCharArray() | % { [Win]::Keys([int]$_); Wait 0.08 } }
$env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'; $env:HUB_GLASS = '1'
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 8; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS')
[Win]::Click(527, 540); Wait 1.5; Keys "2580"; Wait 5; Shot 36-a-alice; Names "alice"
$f = [Win]::Front(); "front $f"; if ($f[2] -ne 684) { [Win]::Keys(0x12, 0x73); Wait 1; Start-Process -FilePath .\target\debug\homehub.exe; Wait 3; [Win]::Click(1000, 170); Wait 0.5; $f = [Win]::Front(); "front $f" }
if ($f[2] -ne 684) { "no start window"; Names "now"; exit }
$x = $f[0] + 66; $y = $f[1] + 570
[Win]::Click($x, $y); Wait 1.5; Shot 36-b-account
[Win]::Click($x + 10, $y - 139); Wait 2; Shot 36-c-locked; Names "locked"
$r = [Win]::Rect("Upcoming events"); [Win]::Right($r[0] + 250, $r[1] + 90); Wait 1; Shot 36-d-menu; Names "menu"
[Win]::Click($r[0] + 270, $r[1] + 105); Wait 1; Shot 36-e-unlock; Names "unlock"; Keys "2580"; Wait 3; Shot 36-f-back; Names "back"
Get-Content D:\app-.txt -Tail 4
