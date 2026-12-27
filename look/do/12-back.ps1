. .\look\tools.ps1
[Win]::Click(362, 954); Wait 1.5; Shot 12-list
$r = [Win]::Rect("Add skill"); "$r"; $y = $r[1] - 304
[Win]::Click(840, 665 + $y); Wait 0.7; [Win]::Click(840, 743 + $y); Wait 0.9; Shot 12-picked
$r = [Win]::Rect("Add skill"); "$r"
[Win]::Click(847, $r[1] + $r[3] - 44); Wait 7; Shot 12-added; "$([Win]::Rect('Add skill'))"
