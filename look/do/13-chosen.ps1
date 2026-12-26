. .\look\tools.ps1
[Win]::Click(620, 278); Wait 3; Shot 13-chosen
[Win]::Click(809, 291); Wait 1.5; Shot 13-line
[Win]::Click(964, 330); Wait 1
[Win]::Click(698, 444); Wait 4; Names "assistant"; Shot 13-assistant
$r = [Win]::Rect("Test copy: Assistant"); "$r"
if ($r) { [Win]::Click($r[0] + 8 + 80, $r[1] + 795); Wait 2.5; Shot 13-tasks }
