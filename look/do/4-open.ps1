. .\look\tools.ps1
$r = [Win]::Rect('Photos'); "Photos is at $r"
[Win]::Click([int]($r[0] + $r[2] * 0.36), [int]($r[1] + $r[3] * 0.62)); Wait 3; Shot 4-open; Names 'a photo is open'
Type '{RIGHT}'; Wait 1.5; Shot 4-next
"--- what the photo says"; Says '' 'Photo,'
Type '{DELETE}'; Wait 1; Shot 4-deleted; Type '^z'; Wait 1.5; Shot 4-back
Type 'e'; Wait 2; Press 'Square' 'Photo,'; Wait 1; Press 'Close' 'Photo,'; Wait 1.5; Shot 4-asks; Names 'it asks'
Press "Don't save" ''; Wait 1.5; Shot 4-closed; Names 'only the photo is closed'
