. .\look\tools.ps1
function Put($words) { [System.Windows.Forms.SendKeys]::SendWait($words); Wait 0.4 }
$s = [Win]::Rect("Wall"); $s[0] += 8; "wall $($s -join ',')"
[Win]::Click($s[0] + 82, $s[1] + 92); Wait 1; Shot 8-open
Put "Back at 4"; Shot 8-typed; [Win]::Click($s[0] + 117, $s[1] + 141); Wait 2; Shot 8-added
[Win]::Click($s[0] + 133, $s[1] + 138); Wait 1; Put "Emma has football at 17:30. The bag is by the door"; Put "^{ENTER}"; Wait 2; Shot 8-two
[Win]::Move($s[0] + 80, $s[1] + 60); [Win]::Wheel(-120); Wait 1; Shot 8-turned
$t = [Win]::Rect("Wall"); [Win]::Click($s[0] + 133, $s[1] + 138); Wait 1; Put "Not this one"; Put "{ESC}"; Wait 1; Shot 8-given-up; Names "end"
Get-Content D:\app-.txt -Tail 8
