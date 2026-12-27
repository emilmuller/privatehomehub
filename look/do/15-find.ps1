. .\look\tools.ps1
[Win]::Click(960, 207); Wait 1
[System.Windows.Forms.SendKeys]::SendWait("weekly"); Wait 4; Shot 15-find
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 4; Shot 15-weekly; Names "weekly"
