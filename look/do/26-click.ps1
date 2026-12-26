. .\look\tools.ps1
$app = App; CloseHub; Wait 1
Open '--open assistant'; Wait 4; [Win]::Click(640, 990); Wait 0.3; [System.Windows.Forms.SendKeys]::SendWait('^n'); Wait 1
[System.Windows.Forms.SendKeys]::SendWait('A tenth birthday, for Ole{ENTER}'); Wait 0.4; CloseHub; Wait 2.6; Shot 26-banner 70
[Win]::Click(1700, 985); Wait 2.5; Names 'after a click on the notification'; Shot 26-clicked 70
[Win]::Keys(0x5B, 0x4E); Wait 2; Shot 26-center 70; [Win]::Keys(0x1B); CloseHub
