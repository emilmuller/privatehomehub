. .\look\tools.ps1
$app = App; Open '--open messages'; Wait 3; $r = [Win]::Rect('Messages'); [Win]::Click($r[0] + 600, $r[1] + 684); Wait 0.5
[System.Windows.Forms.SendKeys]::SendWait('What about at four?{ENTER}'); Wait 0.3; CloseHub; Wait 4.5; Shot 44-banner 60
[Win]::Click(1690, 987); Wait 0.6; [System.Windows.Forms.SendKeys]::SendWait('See you then'); Wait 0.4; Shot 44-typed 70; [Win]::Click(1863, 988); Wait 1.5; Shot 44-sent 60; Names 'after the reply'
Wait 3; Shot 44-again 60; Stop-Process -Id (Hub).Id -Force; Wait 0.4; Running
[Win]::Click(1690, 987); Wait 0.6; [System.Windows.Forms.SendKeys]::SendWait('Bring the dog'); Wait 0.4; Shot 44-typed-off 70; [Win]::Click(1863, 988)
1..3 | % { Wait 3; Shot "44-off-$_" 60 }; Running; Names 'after the reply while it was off'
Open '--open messages'; Wait 4; Shot 44-messages 75; CloseHub
