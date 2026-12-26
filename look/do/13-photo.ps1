. .\look\tools.ps1
function Ours($what) { Names $what | ? { $_ -match '^---|Photo|Save|<- in front' } }
CloseHub 'Messages'; Page 'photos'; Wait 4; $r = [Win]::Rect('Photos'); "Photos is at $r"
$x = [int]($r[0] + $r[2] * 0.36); $y = [int]($r[1] + $r[3] * 0.62)
[Win]::Click($x, $y); Wait 3; Ours 'a photo opens'; Shot 13-open 92
Keys 'f'; Wait 1.5; Ours 'the whole screen'; Keys '{ESC}'; Wait 1; Ours 'as before'
Keys 'e'; Wait 2; Press 'Square' 'Photo,'; Wait 1; Press 'Close' 'Photo,'; Wait 1.5; Shot 13-asks 92; Ours 'it asks'
Press 'Cancel' 'Save your changes?'; Wait 1; Ours 'it stays'
Press 'Close' 'Photo,'; Wait 1.5; Press "Don't save" 'Save your changes?'; Wait 1.5; Shot 13-closed 92; Ours 'only the photo is closed'
Press 'Slideshow' 'Photos'; Wait 2.5; Ours 'a slideshow'; Keys '{ESC}'; Wait 1.5; Ours 'it is over'
[Win]::Click($x, $y); Wait 2.5; Ours 'a photo opens at its usual size'
$p = [Win]::Front(); [Win]::Down($p[0] + 420, $p[1] + 28); [Win]::Glide($p[0] + 420, $p[1] + 28, $p[0] + 960, $p[1] - 100, 30); [Win]::Up(); Wait 1.2; Shot 13-moved 92; Ours 'moved'
Keys '{ESC}'; Wait 1; [Win]::Click($x, $y); Wait 2.5; Ours 'the next one opens where that was'; Shot 13-again 92
