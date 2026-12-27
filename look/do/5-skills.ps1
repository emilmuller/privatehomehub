. .\look\tools.ps1
[Win]::Click(960, 207); Wait 1.5
[System.Windows.Forms.SendKeys]::SendWait("skills"); Wait 3; Shot 5-search
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 6; Shot 5-skills; Names "skills"
