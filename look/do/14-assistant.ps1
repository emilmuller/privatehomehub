. .\look\tools.ps1
$s = [Win]::Rect("Test copy: Smart home"); if ($s) { [Win]::Click($s[0] + $s[2] - 32, $s[1] + 26); Wait 1 }
[Win]::Click(802, 444); Wait 4
$r = [Win]::Rect("Test copy: Assistant"); "$r"
if ($r) {
  $x = $r[0] + 8; $y = $r[1]
  [Win]::Click($x + 80, $y + $r[3] - 8 - 25); Wait 2.5
  [Win]::Click($x + 470, $y + 335); Wait 2; Shot 14-tasks
  [Win]::Click($x + 400, $y + 445); Wait 1.5; Shot 14-task-menu
}
Names "assistant"
