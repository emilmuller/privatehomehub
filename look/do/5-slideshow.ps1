. .\look\tools.ps1
Press 'Slideshow' 'Photos'; Wait 3; Shot 5-slideshow; Names 'the slideshow is on the whole screen'
Type '{ESC}'; Wait 1.5; Names 'it is over'
$r = [Win]::Rect('Photos'); [Win]::Click([int]($r[0] + $r[2] * 0.36), [int]($r[1] + $r[3] * 0.62)); Wait 3; Names 'a photo is where photos were'
Type 'f'; Wait 1.5; Names 'full screen'; Shot 5-full; Type '{ESC}'; Wait 1; Names 'as before'; Type '{ESC}'; Wait 1; Names 'closed'
