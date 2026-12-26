. .\look\tools.ps1
$app = App
CloseHub; Wait 1
Open '--open messages'; Wait 4
Bar
RightClickButton 'Messages'; Wait 2; Shot 12-menu
$b = Button 'Messages'; [Win]::Click([int](($b.L + $b.Right) / 2), 969); Wait 2; [Win]::Keys(0x1B); Strip 12-pinned; Bar
CloseHub; Wait 2; Strip 12-closed; Bar
ClickButton 'Messages'; Wait 3; Names 'opened from the pin'; Strip 12-again; Bar
Open '--open calendar'; Wait 3; Strip 12-with-calendar; Bar
Get-ChildItem "$env:APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar" | % { $s = (New-Object -ComObject WScript.Shell).CreateShortcut($_.FullName); "$($_.Name): $($s.TargetPath) $($s.Arguments) icon $($s.IconLocation)" }
CloseHub; Wait 1; Open '--quit'; Wait 4; Running
'--- cold, from the pin'; ClickButton 'Messages'; Wait 6; Names 'cold from the pin'; Running; Shot 12-cold; CloseHub
