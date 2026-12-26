. .\look\tools.ps1
$app = App; Open '--open messages'; Wait 4; $r = [Win]::Rect('Messages'); "window: $r"; Shot 35-messages 70
# Emma, in the middle of the empty page.
[Win]::Click($r[0] + 636, $r[1] + 385); Wait 1.5; Shot 35-chat 70; Names 'chat'
[System.Windows.Forms.SendKeys]::SendWait('Are you home for dinner?{ENTER}'); Wait 0.3; CloseHub
1..5 | % { Wait 1.2; Shot "35-banner-$_" 70 }
