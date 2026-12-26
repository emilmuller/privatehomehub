. .\look\tools.ps1
Press 'Plant' 'Plants'; Wait 0.4; [System.Windows.Forms.SendKeys]::SendWait('Basil'); Wait 0.4
Press 'Where' 'Plants'; Wait 0.4; [System.Windows.Forms.SendKeys]::SendWait('Kitchen window'); Wait 0.4
Press 'Water every … days' 'Plants'; Wait 0.4; [System.Windows.Forms.SendKeys]::SendWait('3'); Wait 0.6; Shot 13-filled
[Win]::Click(1722, 551); Wait 3; Shot 13-plant
"--- what it says"; Says '' 'plant'
