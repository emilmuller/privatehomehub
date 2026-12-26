. .\look\tools.ps1
$app = App
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
'--- what Windows starts'; (Get-Item $run).Property | % { "$_ = $((Get-ItemProperty $run).$_)" }
CloseHub; Wait 2; Shot 15-stays 60
Open '--open assistant'; Wait 4; [System.Windows.Forms.SendKeys]::SendWait('^n'); Wait 1
[System.Windows.Forms.SendKeys]::SendWait('A third birthday, for Rose{ENTER}'); Wait 0.4; Shot 15-asked 60; CloseHub; Names 'closed'
1..4 | % { Wait 1.5; Shot "15-question-$_" 70 }
[Bar]::Find('New question', $true); Wait 3; Names 'after a click on it'; Shot 15-clicked
CloseHub
