. .\look\tools.ps1
[Win]::Click(1104, 771); Wait 1.5
[System.Windows.Forms.SendKeys]::SendWait("https://github.com/anthropics/skills"); Wait 0.5
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 8
[Win]::Click(598, 502); Wait 2.5
[Win]::Click(840, 664); Wait 0.7; [Win]::Click(840, 742); Wait 0.7; Shot 11-picked
[Win]::Click(847, 934); Wait 6; Shot 11-added
