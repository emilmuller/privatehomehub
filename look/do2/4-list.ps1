. .\look\tools.ps1
function Type($words) { [System.Windows.Forms.SendKeys]::SendWait($words); Wait 0.4 }
function At($n) { "$n $([Win]::Rect('Shopping') -join ',')" }
$s = [Win]::Rect("Shopping"); At "begin"
[Win]::Click($s[0] + 139, $s[1] + 25); Wait 0.8; Shot 4-open; Names "open"
Type "Oat drink"; Shot 4-typed; Type "{ENTER}"; Wait 1.5; Type "Apples{ENTER}"; Wait 1.5; Shot 4-added
# Somebody selects a part of the text, and the widget stays where it is.
Type "Bananas and pears"; [Win]::Down($s[0] + 60, $s[1] + 137); [Win]::Glide($s[0] + 60, $s[1] + 137, $s[0] + 130, $s[1] + 137, 14); [Win]::Up(); Wait 0.5; Shot 4-selected; At "after a selection"
[Win]::Keys(0x12, 0x73); Wait 1; At "after Alt+F4"
[Win]::Keys(0x11, 0x41); Type "{DEL}"; Wait 0.3
# Elsewhere: the start window
$r = [Win]::Rect("Test copy: Private Home Hub"); [Win]::Click($r[0] + 400, $r[1] + 400); Wait 1; Shot 4-left; Names "left"
[Win]::Click($s[0] + 26, $s[1] + 81); Wait 0.7; Shot 4-ticked; [Win]::Click($s[0] + 26, $s[1] + 81); Wait 4; Shot 4-unticked
[Win]::Down($s[0] + 80, $s[1] + 8); [Win]::Glide($s[0] + 80, $s[1] + 8, $s[0] - 320, $s[1] + 90, 40); [Win]::Up(); Wait 1.5; Shot 4-moved; At "after a drag"
Get-Content D:\app-.txt -Tail 8
