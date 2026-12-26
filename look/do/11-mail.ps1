. .\look\tools.ps1
function Ours($what) { Names $what | ? { $_ -match '^---|Photo|Mail|Messages|IMG|<- in front' } }
CloseHub 'Photos'; $r = [Win]::Rect('Mail'); "Mail is at $r"
[Win]::Click($r[0] + 408, $r[1] + 88); Wait 0.5; Keys 'bursdagen'; Wait 2.5; Shot 11-search
[Win]::Click($r[0] + 408, $r[1] + 155); Wait 3; [Win]::Move($r[0] + 900, $r[1] + 600); 1..8 | % { [Win]::Wheel(-120); Wait 0.05 }; Wait 1; Shot 11-mail
"--- what the mail says"; Says 'IMG' 'Mail'
[Win]::Click($r[0] + 968, $r[1] + 588); Wait 3; Shot 11-photo; Ours 'an attachment is open'
"--- what it says"; Says '' 'IMG'
Keys '{RIGHT}'; Wait 1.5; Ours 'the next one'; Keys '{ESC}'; Wait 1.5; Ours 'only the attachment is closed'
