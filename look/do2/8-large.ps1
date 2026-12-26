. .\look\tools.ps1
"scale: $([Win]::Scale(2))"; Wait 5; Names "150%"; Shot 8-a-large
$m = Middle "Weather"; [Win]::Down($m[0], $m[1]); [Win]::Glide($m[0], $m[1], $m[0] - 300, $m[1] + 60, 30); Shot 8-b-dragging; [Win]::Up(); Wait 1; Shot 8-c-dropped; Names "dropped"
"scale: $([Win]::Scale(0))"; Wait 5; Names "100%"; Shot 8-d-small
