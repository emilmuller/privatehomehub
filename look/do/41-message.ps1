. .\look\tools.ps1
$app = App; Get-Process SystemSettings -ErrorAction SilentlyContinue | Stop-Process
Open '--open messages'; Wait 4; $r = [Win]::Rect('Messages'); "window: $r"
[Win]::Click($r[0] + 232, $r[1] + 26); Wait 1.5; Shot 41-new-1 60; $d = [Win]::Rect('New chat'); "dialog: $d"
[Win]::Click($d[0] + 238, $d[1] + 259); Wait 1; Shot 41-new-2 60; $d = [Win]::Rect('New chat'); "dialog: $d"
[Win]::Click(1294, 428); Wait 1; Shot 41-new-3 60; $d = [Win]::Rect('New chat'); "dialog: $d"
[Win]::Click($d[0] + $d[2] - 98, $d[1] + $d[3] - 44); Wait 2; Shot 41-chat 70
[System.Windows.Forms.SendKeys]::SendWait('Are you coming on Sunday?{ENTER}'); Wait 0.4; CloseHub
1..5 | % { Wait 1.2; Shot "41-banner-$_" 70 }
