. .\look\tools.ps1
[Win]::Click(847, 934); Wait 5; Shot 17-added
$r = [Win]::Rect("Add skill"); "$r"
[Win]::Click(756, $r[1] + $r[3] - 44); Wait 5; Shot 17-page; Names "page"
