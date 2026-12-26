. .\look\tools.ps1
$app = App
Open '--open assistant'; Wait 4; [System.Windows.Forms.SendKeys]::SendWait('^n'); Wait 1
[System.Windows.Forms.SendKeys]::SendWait('A fifth birthday, for Mia{ENTER}'); Wait 0.3
Stop-Process -Id (Hub).Id -Force; Wait 8; Shot 16-off 60
Open '--quiet'
1..4 | % { Wait 3; Names "quiet $_"; Shot "16-quiet-$_" 70 }
[Win]::Keys(0x5B, 0x4E); Wait 2; Shot 16-center 70; [Win]::Keys(0x1B)
