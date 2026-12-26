. .\look\tools.ps1
$r = [Win]::Rect("Upcoming events"); [Win]::Click($r[0] + 160, $r[1] + 36); Wait 3; Shot 4-a-event; Names "event"
[Win]::Keys(0x1B); Wait 1; Names "esc"
$r = [Win]::Rect("Needs attention"); [Win]::Click($r[0] + 60, $r[1] + 22); Wait 4; Shot 4-b-attention; Names "attention"
[Win]::Keys(0x12, 0x73); Wait 1.5; Names "alt f4"
