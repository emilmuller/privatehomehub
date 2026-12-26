. .\look\tools.ps1
"scale: $([Win]::Scale(2))"; Wait 5; Names "150%"; Shot 9-a-large
$m = Middle "Weather"; [Win]::Down($m[0], $m[1]); [Win]::Glide($m[0], $m[1], $m[0] - 300, $m[1] + 60, 30); Shot 9-b-dragging; [Win]::Up(); Wait 1; Shot 9-c-dropped; Names "dropped"
"scale: $([Win]::Scale(0))"; Wait 5; Names "100%"; Shot 9-d-small
