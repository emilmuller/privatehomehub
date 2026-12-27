. .\look\tools.ps1
$r = [Win]::Rect("Add skill"); [Win]::Click(598, $r[1] + 150); Wait 0.3
[System.Windows.Forms.SendKeys]::SendWait("^a"); Wait 0.2
[System.Windows.Forms.SendKeys]::SendWait("https://github.com/anthropics/claude-code-action/blob/main/CLAUDE.md"); Wait 0.5
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 7; Shot 16-found
$r = [Win]::Rect("Add skill"); "$r"; [Win]::Click(598, $r[1] + 197); Wait 2.5; Shot 16-read
$r = [Win]::Rect("Add skill"); "$r"
