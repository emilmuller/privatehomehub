. .\look\tools.ps1
function Keys($s) { $s.ToUpper().ToCharArray() | % { [Win]::Keys([int]$_); Wait 0.08 } }
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'; $env:HUB_GLASS = '1'
[Win]::Keys(0x12, 0x73); Wait 1
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app2.txt -RedirectStandardError D:\app2-errors.txt
Wait 4; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS')
$f = [Win]::Front(); "front $f"; Shot 26-a-start; Names "start"; if ($f[2] -ne 684) { "no start window"; exit }
$x = $f[0] + 66; $y = $f[1] + 710
[Win]::Click($x, $y); Wait 1.5; Shot 26-b-account; Names "account"
[Win]::Click($x + 10, $y - 77); Wait 2.5; Shot 26-c-share; Names "share"
$r = [Win]::Front(); "front $r"; if ($r[2] -ne 456) { "no dialog"; exit }
[Win]::Click($r[0] + $r[2] - 74, $r[1] + $r[3] - 38); Wait 1.5
Keys "2580"; Wait 1.5; Keys "2580"; Wait 3; Shot 26-d-door
Keys "bob"; [Win]::Keys(9); Keys "123"; [Win]::Keys(13); Wait 4
Keys "1470"; Wait 1.5; Keys "1470"; Wait 5; Shot 26-e-bob; Names "bob"
