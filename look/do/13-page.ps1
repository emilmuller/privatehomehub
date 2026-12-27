. .\look\tools.ps1
[Win]::Click(844, 436); Wait 1.5
[Win]::Click(1104, 771); Wait 1.5
[System.Windows.Forms.SendKeys]::SendWait("https://github.com/anthropics/claude-cookbooks/blob/main/CLAUDE.md"); Wait 0.5
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 7; Shot 13-found
$r = [Win]::Rect("Add skill"); [Win]::Click(598, $r[1] + 197); Wait 2.5; Shot 13-read; Names "read"
