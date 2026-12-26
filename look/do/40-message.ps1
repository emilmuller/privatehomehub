. .\look\tools.ps1
$app = App; [Win]::Keys(0x5B, 0x4E); Wait 2; Shot 40-center-before 75; [Win]::Keys(0x1B); Wait 0.5
Open '--open messages'; Wait 4; $r = [Win]::Rect('Messages'); "window: $r"
# Emma, in the middle of the empty page, and without the assistant.
[Win]::Click($r[0] + 644, $r[1] + 385); Wait 1.5; [Win]::Click(1294, 428); Wait 0.7; Shot 40-new 70; $d = [Win]::Rect('New chat'); "dialog: $d"
[System.Windows.Forms.SendKeys]::SendWait('{ENTER}'); Wait 1.5; if ([Win]::Rect('New chat')) { $d = [Win]::Rect('New chat'); [Win]::Click($d[0] + $d[2] - 90, $d[1] + $d[3] - 44); Wait 2 }; Shot 40-chat 70
[System.Windows.Forms.SendKeys]::SendWait('Are you home for dinner?{ENTER}'); Wait 0.5; Shot 40-said 70; CloseHub
1..5 | % { Wait 1.2; Shot "40-banner-$_" 70 }
