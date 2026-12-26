. .\look\tools.ps1
[Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 2; Shot 4-now; Names "now"
[Win]::Click(1590, 1056); Wait 3
[System.Windows.Forms.SendKeys]::SendWait("connectors"); Wait 3; Shot 4-search
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 6; Shot 4-connectors; Names "connectors"
