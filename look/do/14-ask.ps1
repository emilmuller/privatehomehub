. .\look\tools.ps1
function Ours($what) { Names $what | ? { $_ -match '^---|Photo|Save|<- in front' } }
Ours 'before'; Keys 'e'; Wait 2; Press 'Square' 'Photo,'; Wait 1; Press 'Close' 'Photo,'; Wait 1.5; Ours 'it asks'
"--- what the question says"; Says 'a' 'Save'; Says 'save' 'Photo'
$q = [Win]::Rect('Save your changes?'); [Win]::Click([int]($q[0] + $q[2] / 2), $q[1] + $q[3] - 34); Wait 1; Ours 'Cancel: it stays'
Press 'Close' 'Photo,'; Wait 1.5; $q = [Win]::Rect('Save your changes?'); [Win]::Click([int]($q[0] + $q[2] / 2), $q[1] + $q[3] - 70); Wait 1.5; Ours "Don't save: only the photo is closed"
Press 'Slideshow' 'Photos'; Wait 2.5; Ours 'a slideshow'; Keys '{ESC}'; Wait 1.5; Ours 'it is over'
$r = [Win]::Rect('Photos'); [Win]::Click([int]($r[0] + $r[2] * 0.36), [int]($r[1] + $r[3] * 0.62)); Wait 2.5; Ours 'a photo opens at its usual size'
