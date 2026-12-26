. .\look\tools.ps1
$app = App
& $app --open messages; Wait 4
Bar
$b = [Bar]::Buttons() | ? { $_.Name -like 'Messages*' } | Select-Object -First 1; "button: $b"
[Win]::Right([int](($b.L + $b.Right) / 2), [int](($b.T + $b.B) / 2)); Wait 2; Shot 5-menu
[Bar]::Find('Pin to taskbar', $true); Wait 2; [Win]::Keys(0x1B); Strip 5-pinned; Bar
CloseHub; Wait 2; Strip 5-closed; Bar
$b = [Bar]::Buttons() | ? { $_.Name -like 'Messages*' } | Select-Object -First 1; "pin: $b"
[Win]::Click([int](($b.L + $b.Right) / 2), [int](($b.T + $b.B) / 2)); Wait 3; Names 'opened from the pin'; Strip 5-again; Bar
Get-ChildItem "$env:APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar" | % { $s = (New-Object -ComObject WScript.Shell).CreateShortcut($_.FullName); "$($_.Name): $($s.TargetPath) $($s.Arguments) icon $($s.IconLocation)" }
