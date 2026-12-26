. .\look\tools.ps1
Page 'mail'; Press 'Archive' 'Mail'; Wait 1.2; Shot 12-archive; Says 'ndo' ''
Keys '{ESC}'
# The first Archive is the place in the sidebar. This one is on the first email.
Press 'Inbox' 'Mail'; Wait 1; [Win]::Click(1128, 208); Wait 1; Shot 12-archived; "--- undo"; Says 'ndo' ''; Press 'Undo' ''; Wait 1.5; Shot 12-undone
[Win]::Click(980, 430); Wait 3; Shot 12-read
Log 12
