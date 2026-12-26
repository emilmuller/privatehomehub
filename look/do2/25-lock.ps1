. .\look\tools.ps1
function Keys($s) { $s.ToUpper().ToCharArray() | % { [Win]::Keys([int]$_); Wait 0.08 } }
$f = [Win]::Front(); "front $f"; $x = $f[0] + 66; $y = $f[1] + 710
[Win]::Click($x, $y); Wait 1.5; Shot 25-a-account; Names "account"
[Win]::Click($x + 10, $y - 139); Wait 0.05; Shot 25-b-at-once; Wait 0.2; Shot 25-c-soon; Wait 2; Shot 25-d-locked; Names "locked"
$m = Middle "Weather"; "$m"; [Win]::Click($m[0], $m[1]); Wait 2; Shot 25-e-door; Names "door"
Keys "1470"; Wait 0.3; Shot 25-f-coming; Wait 4; Shot 25-g-back; Names "back"
Get-Content D:\app-.txt -Tail 8
