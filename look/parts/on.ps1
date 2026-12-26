. .\look\tools.ps1
. .\look\tree.ps1
$t = "$env:RUNNER_TEMP"
$ae = [System.Windows.Automation.AutomationElement]
# What the app says about itself to a screen reader: where something with this name is.
function Things($title) {
  $c = New-Object System.Windows.Automation.PropertyCondition($ae::NameProperty, $title)
  $w = $ae::RootElement.FindFirst([System.Windows.Automation.TreeScope]::Children, $c)
  if (!$w) { return @() }
  $w.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
}
function Press($title, $name) {
  $one = Things $title | ? { $_.Current.Name -like $name } | select -First 1
  if (!$one) { "nothing named $name"; return }
  $r = $one.Current.BoundingRectangle; "$name at $r"
  [Win]::Click([int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2))
}
$p = Get-Process homehub | sort StartTime | select -First 1
Things "Settings" | select -First 120 | % { "$($_.Current.ControlType.ProgrammaticName) '$($_.Current.Name)' $($_.Current.BoundingRectangle)" }
Press "Settings" "Snowy church*"; Wait 3; Shot 3-a-church
$r = [Win]::Rect("Settings"); [Win]::Move($r[0] + $r[2] - 200, $r[1] + [int]($r[3] / 2)); 1..12 | % { [Win]::Wheel(-240); Wait 0.05 }; Wait 1; Shot 3-b-below
Things "Settings" | ? { $_.Current.Name -match 'wallpaper|^On$|^Off$' } | % { "$($_.Current.ControlType.ProgrammaticName) '$($_.Current.Name)' $($_.Current.BoundingRectangle)" }
Press "Settings" "Off"; Wait 12; Shot 3-b-on
[Tree]::Desktop()
[Win]::Keys(0x5B, 0x44); Wait 4; Shot 3-c-desktop; Load 5
Wait 1; Shot 3-d-desktop
Get-ChildItem "$t\appdata" -Recurse -Depth 3 | % { $_.FullName } | select -First 40
Get-Content "$t\app.txt" -Tail 25; Get-Content "$t\app-errors.txt" -Tail 15
