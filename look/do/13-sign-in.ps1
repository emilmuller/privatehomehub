. .\look\tools.ps1
[Win]::Click(823, 600); Wait 10; Shot 13-browser; Names "browser"
[System.Windows.Forms.SendKeys]::SendWait("{TAB}{ENTER}"); Wait 2; Shot 13-allowed; Names "allowed"
Wait 4; Shot 13-later; Names "later"
