. .\look\tools.ps1
function Keys($s) { $s.ToUpper().ToCharArray() | % { [Win]::Keys([int]$_); Wait 0.08 } }
$r = [Win]::Front(); "front $r"
[Win]::Click($r[0] + $r[2] - 74, $r[1] + $r[3] - 38); Wait 1.5; Shot 17-a-pin; Names "pin"
Keys "2580"; Wait 1.5; Keys "2580"; Wait 0.1; Shot 17-b-at-once; Wait 0.3; Shot 17-c-soon; Wait 2.5; Shot 17-d-door; Names "door"
Keys "bob"; [Win]::Keys(9); Keys "123"; [Win]::Keys(13); Wait 4; Shot 17-e-in; Names "in"
Keys "1470"; Wait 1.5; Keys "1470"; Wait 5; Shot 17-f-bob; Names "bob"
