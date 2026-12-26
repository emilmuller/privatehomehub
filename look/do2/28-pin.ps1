. .\look\tools.ps1
function Keys($s) { $s.ToUpper().ToCharArray() | % { [Win]::Keys([int]$_); Wait 0.08 } }
[Win]::Click(1000, 170); Wait 0.5
$f = [Win]::Front(); "front $f"; if ($f[2] -ne 684) { "no start window"; exit }
$x = $f[0] + 66; $y = $f[1] + 570
[Win]::Click($x, $y); Wait 1.5; Shot 28-b-account; Names "account"
[Win]::Click($x + 10, $y - 77); Wait 2.5; Shot 28-c-share; Names "share"
$r = [Win]::Front(); "front $r"; if ($r[2] -ne 456) { "no dialog"; exit }
[Win]::Click($r[0] + $r[2] - 74, $r[1] + $r[3] - 38); Wait 1.5
Keys "2580"; Wait 1.5; Keys "2580"; Wait 3; Shot 28-d-door
Keys "bob"; [Win]::Keys(9); Keys "123"; [Win]::Keys(13); Wait 4
Keys "1470"; Wait 1.5; Keys "1470"; Wait 5; Shot 28-e-bob; Names "bob"
