. .\look\tools.ps1
function Keys($s) { $s.ToUpper().ToCharArray() | % { [Win]::Keys([int]$_); Wait 0.08 } }
$f = [Win]::Front(); "front $f"; $x = $f[0] + 66; $y = $f[1] + 710
[Win]::Click($x, $y); Wait 1.5; Shot 18-a-account; Names "account"
[Win]::Click($x + 25, $y - 108); Wait 0.1; Shot 18-b-at-once; Wait 0.3; Shot 18-c-soon; Wait 2.5; Shot 18-d-door; Names "door"
Keys "2580"; Wait 0.5; Shot 18-e-coming; Wait 4; Shot 18-f-alice; Names "alice"
Get-Content D:\app-.txt -Tail 12
