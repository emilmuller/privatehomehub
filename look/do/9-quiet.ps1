. .\look\tools.ps1
$app = App
& $app --ask; Wait 3
[System.Windows.Forms.SendKeys]::SendWait('^n'); Wait 0.5
[System.Windows.Forms.SendKeys]::SendWait('A birthday page for Mia, please plan it{ENTER}'); Wait 0.3
Stop-Process -Id (Hub).Id -Force; Wait 8; Shot 9-off 60
Start-Process $app -ArgumentList '--quiet'
1..4 | % { Wait 3; Names "quiet $_"; Shot "9-quiet-$_" 70 }
