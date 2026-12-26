. .\look\tools.ps1
function Put($words) { [System.Windows.Forms.SendKeys]::SendWait($words); Wait 0.4 }
function At($n) { "$n $([Win]::Rect('Shopping') -join ',')" }
$s = [Win]::Rect("Shopping"); $s[0] += 8; At "begin"
[Win]::Click($s[0] + 139, $s[1] + 25); Wait 0.8; Shot 6-open
Put "Oat drink"; Shot 6-typed; Put "{ENTER}"; Wait 0.12; Shot 6-coming; Wait 1.5; Put "Apples{ENTER}"; Wait 1.5; Shot 6-added
# Somebody selects a part of the text, and the widget stays where it is.
Put "Bananas and"; [Win]::Down($s[0] + 60, $s[1] + 137); [Win]::Glide($s[0] + 60, $s[1] + 137, $s[0] + 130, $s[1] + 137, 14); [Win]::Up(); Wait 0.5; Shot 6-selected; At "after a selection"
[Win]::Keys(0x12, 0x73); Wait 1; At "after Alt+F4"
[Win]::Keys(0x11, 0x41); Put "{DEL}"; Wait 0.3
# Elsewhere: the start window
$r = [Win]::Rect("Test copy: Private Home Hub"); [Win]::Click($r[0] + 400, $r[1] + 400); Wait 1; Shot 6-left
[Win]::Move($s[0] + 80, $s[1] + 100); [Win]::Wheel(1200); Wait 1
[Win]::Click($s[0] + 26, $s[1] + 81); Wait 0.7; Shot 6-ticked; [Win]::Click($s[0] + 26, $s[1] + 81); Wait 4; Shot 6-unticked
Get-Content D:\app-.txt -Tail 3
