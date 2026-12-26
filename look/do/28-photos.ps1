. .\look\tools.ps1
Page 'photos'; Wait 2; Shot 28-wall; Names 'the wall'; $r = [Win]::Front(); "front $r"
[Win]::Click(700, 420); Wait 4; Shot 28-photo; Names 'a photo'
$r = [Win]::Front(); $x = $r[0] + [int]($r[2] / 2); $y = $r[1] + [int]($r[3] / 2)
[Win]::Move($x, $y); foreach ($i in 1..4) { [Win]::Wheel(120); Wait 0.15 }; Wait 1; Shot 28-near
[Win]::Glide($x, $y, $x - 5, $y, 3); [Win]::Down($x, $y); [Win]::Glide($x, $y, $x - 200, $y - 80, 15); [Win]::Up(); Wait 1; Shot 28-dragged
[Win]::Click($x, $y); Wait 0.1; [Win]::Click($x, $y); Wait 1.5; Shot 28-back
[Win]::Keys(0x27); Wait 2; Shot 28-next
Keys 'i'; Wait 2; Shot 28-sheet; Keys 'i'; Wait 1
[Win]::Move($x, $y); [Win]::Click($x, $y); Wait 0.05; [Win]::Click($x, $y); Wait 2; Shot 28-full; Keys '{ESC}'; Wait 1.5; Shot 28-out
Says '' '' | Select-Object -First 40
Log 12
