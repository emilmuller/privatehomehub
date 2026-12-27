. .\look\tools.ps1
[Win]::Click(560, 586); Wait 2; Shot 10-read; Names "read"
[System.Windows.Forms.SendKeys]::SendWait("{ESC}"); Wait 1.5; Shot 10-back; Names "back"
