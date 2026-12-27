. .\look\tools.ps1
Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force; Wait 1
$b = [Bar]::Buttons() | ? { $_.Name -like 'Settings - *' } | Select-Object -First 1; [Win]::Click([int](($b.L + $b.Right) / 2), [int](($b.T + $b.B) / 2)); Wait 1.5
Press 'Privacy' 'Settings'; Wait 2.5; Shot 12-privacy
Says '' 'Settings' | ? { $_ -notmatch 'ListItem' } | Select-Object -First 40
$b = [Bar]::Buttons() | ? { $_.Name -like 'Photos - *' } | Select-Object -First 1; [Win]::Click([int](($b.L + $b.Right) / 2), [int](($b.T + $b.B) / 2)); Wait 1.5
Press 'Share' 'Photos'; Wait 2; Press 'Turn off link'; Wait 2; Shot 12-off
Says 'link' '' | Select-Object -First 20
$here = (Get-Content "$env:RUNNER_TEMP\link.txt").Trim()
$shell = New-Object -ComObject Shell.Application; $shell.MinimizeAll(); Wait 1
Start-Process "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe" -ArgumentList '--no-first-run','--no-default-browser-check','--hide-crash-restore-bubble','--start-maximized',"--user-data-dir=$env:RUNNER_TEMP\edge",$here
Wait 7; Shot 12-dead
Log 6
