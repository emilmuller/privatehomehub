. .\look\tools.ps1
Names "before"
$m = Middle "Weather"; "$m"
[Win]::Down($m[0], $m[1]); [Win]::Glide($m[0], $m[1], $m[0] - 700, $m[1] + 130, 30); Shot 3-a-dragging
[Win]::Up(); Wait 1; Names "dropped"; Shot 3-b-dropped
# close to the edge of another one, so that it snaps
$e = [Win]::Rect("Upcoming events"); $w = [Win]::Rect("Weather"); $m = Middle "Weather"
$tox = $e[0] - $w[2] - 18 + [int]($w[2] / 2) + 9; $toy = $e[1] + [int]($w[3] / 2) + 7
[Win]::Down($m[0], $m[1]); [Win]::Glide($m[0], $m[1], $tox, $toy, 30); Wait 0.5; Shot 3-c-near
[Win]::Up(); Wait 1; Names "snapped"; Shot 3-d-snapped
