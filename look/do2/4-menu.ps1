. .\look\tools.ps1
$m = Middle "Weather"; [Win]::Right($m[0], $m[1]); Wait 1; Shot 4-a-menu; Names "menu"
[Win]::Keys(0x1B); Wait 1; Names "closed"
$r = [Win]::Rect("Upcoming events"); [Win]::Click($r[0] + 160, $r[1] + 36); Wait 3; Shot 4-b-event; Names "event"
