. .\look\tools.ps1
$here = (Get-Content "$env:RUNNER_TEMP\link.txt").Trim()
$edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
Start-Process $edge -ArgumentList '--no-first-run','--no-default-browser-check','--start-maximized',"--user-data-dir=$env:RUNNER_TEMP\edge",$here
Wait 12; Shot 8-album
[Win]::Click(700, 700); Wait 3; Shot 8-photo
