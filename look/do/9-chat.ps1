. .\look\tools.ps1
[Win]::Click(1268, 372); Wait 4; [Win]::Click(140, 392); Wait 1; [System.Windows.Forms.SendKeys]::SendWait("rank"); Wait 1.5; [Win]::Click(100, 435); Wait 2; [Win]::Click(903, 415); Wait 1.5; Shot 9-reset
$s = [Win]::Rect("Test copy: Settings"); [Win]::Click($s[0] + $s[2] - 32, $s[1] + 26); Wait 1
[Win]::Click(1000, 1010); Wait 0.5; $r = [Win]::Rect("Test copy: Assistant"); [Win]::Click(145, 271); Wait 1.5
[Win]::Click(915, 230); Wait 1.5; Shot 9-menu; [System.Windows.Forms.SendKeys]::SendWait("{ESC}"); Wait 0.7
[Win]::Click(765, 605); Wait 0.5; [System.Windows.Forms.SendKeys]::SendWait("Make a page for our game nights{ENTER}"); Wait 3; Shot 9-writes; Wait 12; Shot 9-chat
