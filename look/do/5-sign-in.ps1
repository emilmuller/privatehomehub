. .\look\tools.ps1
[Win]::Click(1590, 993); Wait 1
[System.Windows.Forms.SendKeys]::SendWait("what is in my private notebook?"); Wait 1
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 6; Shot 5-asked; Names "asked"
