. .\look\tools.ps1
function Ours($what) { Names $what | ? { $_ -match '^---|Photo|Mail|Messages|Files|Save|<- in front' } }
Keys '{ESC}'; Wait 1.2; Ours 'the slideshow is over'
$r = [Win]::Rect('Photos'); $x = [int]($r[0] + $r[2] * 0.36); $y = [int]($r[1] + $r[3] * 0.62)
[Win]::Click($x, $y); Wait 3; Ours 'a photo opens where photos were, and not on the whole screen'; Shot 10-open
Keys '{RIGHT}'; Wait 1.5; Shot 10-next; Ours 'the next one'
Keys '{DELETE}'; Wait 1; Shot 10-deleted; Keys '^z'; Wait 1.5; Shot 10-back
Keys 'f'; Wait 1.5; Shot 10-full; Ours 'the whole screen'; Keys '{ESC}'; Wait 1; Ours 'as before'
Keys 'e'; Wait 2; Press 'Square' 'Photo,'; Wait 1; Press 'Close' 'Photo,'; Wait 1.5; Shot 10-asks; Ours 'it asks'
Press 'Cancel' 'Save your changes?'; Wait 1; Ours 'it stays'
Press 'Close' 'Photo,'; Wait 1.5; Press "Don't save" 'Save your changes?'; Wait 1.5; Shot 10-closed; Ours 'only the photo is closed'
