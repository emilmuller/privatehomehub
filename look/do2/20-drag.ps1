. .\look\tools.ps1
Get-Process homehub | Format-Table Id, WorkingSet64, CPU
[Win]::Keys(0x5B, 0x44); Wait 2; Names "show desktop"; Shot 20-0
$m = Middle "Weather"; "$m"
[Win]::Down($m[0], $m[1]); [Win]::Glide($m[0], $m[1], $m[0] - 300, $m[1] + 130, 30); Shot 20-a-dragging
[Win]::Up(); Wait 1; Names "dropped"; Shot 20-b-dropped
$e = [Win]::Rect("Upcoming events"); $w = [Win]::Rect("Weather"); $m = Middle "Weather"
$tox = $e[0] - $w[2] - 18 + [int]($w[2] / 2) + 9; $toy = $e[1] + [int]($w[3] / 2) + 7
[Win]::Down($m[0], $m[1]); [Win]::Glide($m[0], $m[1], $tox, $toy, 30); Wait 0.5; Shot 20-c-near
[Win]::Up(); Wait 1; Names "snapped"; Shot 20-d-snapped
$m = Middle "Weather"; [Win]::Right($m[0], $m[1]); Wait 1; Shot 20-e-menu; Names "menu"
[Win]::Keys(0x1B); Wait 1; Names "closed"
