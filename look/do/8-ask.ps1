. .\look\tools.ps1
$app = App
'--- what Windows starts'; (Get-Item 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run').Property | % { "$_ = $((Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run').$_)" }
CloseHub; Wait 2; Shot 8-stays
& $app --ask; Wait 3; Shot 8-panel
[System.Windows.Forms.SendKeys]::SendWait('Plan a birthday for Leo{ENTER}'); Wait 0.5; [Win]::Keys(0x1B); Wait 0.3; CloseHub; Names 'closed'
1..4 | % { Wait 1.5; Shot "8-question-$_" 70 }
[Bar]::Find('answer from you', $false)
[Win]::Click(1700, 940); Wait 3; Names 'after a click on it'; Shot 8-clicked
CloseHub
