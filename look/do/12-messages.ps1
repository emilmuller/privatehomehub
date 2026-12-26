. .\look\tools.ps1
function Ours($what) { Names $what | ? { $_ -match '^---|Photo|Mail|Messages|<- in front' } }
CloseHub 'Mail'; $r = [Win]::Rect('Messages'); "Messages is at $r"
[Win]::Click($r[0] + 158, $r[1] + 566); Wait 2.5; Shot 12-chat
[Win]::Click($r[0] + 468, $r[1] + 228); Wait 3; Shot 12-photo; Ours 'a picture is open'
"--- what it says"; Says '' 'Photo from'
Press 'Close' 'Photo from'; Wait 1.5; Shot 12-closed; Ours 'only the picture is closed'
