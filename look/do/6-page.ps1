. .\look\tools.ps1
[Win]::Click(850, 142); Wait 1
[System.Windows.Forms.SendKeys]::SendWait("connectors"); Wait 3; Shot 6-search
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 6; Shot 6-page; Names "page"
