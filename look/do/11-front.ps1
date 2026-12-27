. .\look\tools.ps1
Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force; Wait 1
Press 'Done' 'Photos'; Press 'Done' 'Share'; Wait 1
$shell = New-Object -ComObject Shell.Application; $shell.MinimizeAll(); Wait 1.5
$here = (Get-Content "$env:RUNNER_TEMP\link.txt").Trim()
$edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
Start-Process $edge -ArgumentList '--no-first-run','--no-default-browser-check','--hide-crash-restore-bubble','--start-maximized',"--user-data-dir=$env:RUNNER_TEMP\edge",$here
Wait 8; Shot 11-album
[Win]::Click(1700, 850); Wait 4; Shot 11-photo
[System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Wait 1
[System.Windows.Forms.SendKeys]::SendWait('^{END}'); Wait 3; Shot 11-end
