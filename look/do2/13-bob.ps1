. .\look\tools.ps1
function Type($s) { $s.ToUpper().ToCharArray() | % { [Win]::Keys([int]$_); Wait 0.08 } }
$r = [Win]::Rect("Share this computer"); "share $r"; if (!$r) { $r = [Win]::Front(); "front $r" }
[Win]::Click($r[0] + $r[2] - 74, $r[1] + $r[3] - 38); Wait 1.5; Shot 13-a-pin
Type "2580"; Wait 1.5; Type "2580"; Wait 0.1; Shot 13-b-at-once; Wait 0.3; Shot 13-c-soon; Wait 2.5; Shot 13-d-door; Names "door"
Type "bob"; [Win]::Keys(9); Type "123"; [Win]::Keys(13); Wait 4; Shot 13-e-in; Names "in"
Type "1470"; Wait 1.5; Type "1470"; Wait 5; Shot 13-f-bob; Names "bob"
