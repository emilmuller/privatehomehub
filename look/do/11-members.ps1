. .\look\tools.ps1
$r = [Win]::Rect("Test copy: Messages"); $x = $r[0] + 8; $y = $r[1]
[Win]::Click($x + 145, $y + 337); Wait 2.5; Shot 11-chat
[Win]::Click($x + 400, $y + 26); Wait 2; Shot 11-members; Names "members"
