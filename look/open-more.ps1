. .\look\tools.ps1
$app = App
foreach ($key in 'calendar', 'files', 'photos', 'weather', 'messages') { Open "--open $key"; Wait 1.5 }
foreach ($other in 'charmap', 'msinfo32', 'dxdiag', 'cleanmgr') { Start-Process $other; Wait 1.5 }
CloseHub 'Calendar'; Wait 1.5; CloseHub 'Files'; Wait 1.5
Get-Process charmap, msinfo32, dxdiag, cleanmgr -ErrorAction SilentlyContinue | Stop-Process; Wait 2
CloseHub
