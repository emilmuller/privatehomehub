. .\look\tools.ps1
[Win]::Click(698, 262); Wait 4; Names "messages"
$r = [Win]::Rect("Messages"); "$r"
# The Family chat, then its members.
[Win]::Click($r[0] + 145, $r[1] + 337); Wait 2.5; Shot 10-chat
[Win]::Click($r[0] + 400, $r[1] + 26); Wait 2; Shot 10-members; Names "members"
