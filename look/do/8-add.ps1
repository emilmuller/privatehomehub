. .\look\tools.ps1
[Win]::Click(1104, 771); Wait 1.5; Shot 8-dialog; Names "dialog"
[System.Windows.Forms.SendKeys]::SendWait("https://github.com/anthropics/skills"); Wait 0.7; Shot 8-typed
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 9; Shot 8-found
