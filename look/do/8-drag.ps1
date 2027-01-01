. .\look\tools.ps1
[Win]::Down(281, 547); [Win]::Glide(281, 547, 281, 500, 20); [Win]::Glide(281, 500, 281, 486, 10); Wait 0.5; Shot 8-dragging
[Win]::Glide(281, 486, 281, 478, 5); [Win]::Up(); Wait 1.5; Shot 8-dragged
$s = [Win]::Rect("Test copy: Settings"); [Win]::Click($s[0] + $s[2] - 32, $s[1] + 26); Wait 1
[Win]::Click(1166, 372); Wait 5; Shot 8-assistant; Names "assistant"
$r = [Win]::Rect("Test copy: Assistant"); "$r"
