. .\look\tools.ps1
$app = App; CloseHub; Wait 1
Open '--open assistant'; Wait 4; [Win]::Click(640, 990); Wait 0.3; [System.Windows.Forms.SendKeys]::SendWait('^n'); Wait 1
[System.Windows.Forms.SendKeys]::SendWait('A sixth birthday, for Ada{ENTER}'); Wait 0.4; Shot 21-asked 70; CloseHub
1..4 | % { Wait 1.2; Shot "21-question-$_" 70 }
