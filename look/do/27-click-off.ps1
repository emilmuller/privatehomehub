. .\look\tools.ps1
$app = App; CloseHub; Wait 1
Open '--open assistant'; Wait 4; [Win]::Click(640, 990); Wait 0.3; [System.Windows.Forms.SendKeys]::SendWait('^n'); Wait 1
[System.Windows.Forms.SendKeys]::SendWait('A twelfth birthday, for Siri{ENTER}'); Wait 0.4; CloseHub; Wait 9
Stop-Process -Id (Hub).Id -Force; Wait 1; Running
[Win]::Keys(0x5B, 0x4E); Wait 2; Shot 27-center 70; [Win]::Click(1700, 160); Wait 5; Running; Names 'after a click on an old one'; Shot 27-clicked 70
[Win]::Keys(0x1B); Wait 1; [Win]::Keys(0x5B, 0x4E); Wait 2; Shot 27-center-after 70; [Win]::Keys(0x1B)
Open '--quiet'; Wait 5
