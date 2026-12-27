. .\look\tools.ps1
Press 'Close' 'Settings'; Wait 1
[Win]::Click(600, 270); Wait 1
Press 'Share' 'Photos'; Wait 2.5; Shot 7-share
Press 'Create link' 'Photos'; Wait 3; Shot 7-created
$link = [System.Windows.Forms.Clipboard]::GetText(); "in the clipboard: $($link.Length) letters, begins with $($link.Substring(0, [Math]::Min(34, $link.Length)))"
$here = $link -replace '^https://home\.example\.com', 'http://127.0.0.1:7481'
Set-Content "$env:RUNNER_TEMP\link.txt" $here
Says '' 'Photos' | ? { $_ -notmatch 'ListItem|Visible' } | Select-Object -Last 25
