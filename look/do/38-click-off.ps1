. .\look\tools.ps1
$app = App; Open '--open assistant'; Wait 4; [Win]::Click(640, 990); Wait 0.3; [System.Windows.Forms.SendKeys]::SendWait('^n'); Wait 1
[System.Windows.Forms.SendKeys]::SendWait('A ninth birthday, for Eva{ENTER}'); Wait 0.4; CloseHub; Wait 12
Stop-Process -Id (Hub).Id -Force; Wait 2; Running
[Win]::Keys(0x5B, 0x4E); Wait 2; Shot 38-center 75; [Win]::Click(1700, 160)
1..4 | % { Wait 2.5; Names "after a click, $_"; Shot "38-clicked-$_" 70 }; Running; CloseHub
