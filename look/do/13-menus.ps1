. .\look\tools.ps1
[Win]::Click(580, 838); Wait 2; Shot 13-details; [System.Windows.Forms.SendKeys]::SendWait("{ESC}"); Wait 0.5
$s = [Win]::Rect("Test copy: Assistant"); [Win]::Click($s[0] + $s[2] - 32, $s[1] + 26); Wait 1.5
$s = [Win]::Rect("Test copy: Smart home"); "$s"; [Win]::Click($s[0] + 715, $s[1] + 24); Wait 1.5; Shot 13-automations
