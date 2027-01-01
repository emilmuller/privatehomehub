. .\look\tools.ps1
$r = [Win]::Rect("Test copy: Assistant"); [Win]::Click($r[0] + 500, $r[1] + 26); Wait 0.5
[Win]::Click(432, 863); Wait 9; Shot 11-chat
foreach ($t in "Assistant", "Mail", "Settings") { $s = [Win]::Rect("Test copy: $t"); if ($s) { [Win]::Click($s[0] + 500, $s[1] + 26); Wait 0.5; [Win]::Click($s[0] + $s[2] - 32, $s[1] + 26); Wait 1 } }
[Win]::Click(1062, 372); Wait 5; Shot 11-house; Names "house"
