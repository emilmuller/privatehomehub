. .\look\tools.ps1
[Win]::Click(1104, 659); Wait 1.5; $r = [Win]::Rect("Add skill"); "$r"
[Win]::Click($r[0] + 460, $r[1] + 210); Wait 8; Shot 21-list; $r = [Win]::Rect("Add skill"); "$r"
[Win]::Click($r[0] + 270, $r[1] + 282); Wait 2.5; Shot 21-one; $r = [Win]::Rect("Add skill"); "$r"
[Win]::Click($r[0] + 551, $r[1] + 72); Wait 1; Shot 21-on
