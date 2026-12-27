. .\look\tools.ps1
[Win]::Click(413, 742); Wait 4; Shot 8-dialog
[System.Windows.Forms.SendKeys]::SendWait("D:\skill\weekly-menu.zip"); Wait 1
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 4; Shot 8-review; Names "review"
