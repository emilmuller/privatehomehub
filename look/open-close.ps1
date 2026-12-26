# Opens and closes windows of the hub and of others while something else watches.
. .\look\tools.ps1
$app = App
foreach ($key in 'calendar', 'files', 'photos', 'weather', 'messages') { Start-Process $app -ArgumentList "--open $key"; Wait 1.2 }
1..4 | % { Start-Process notepad; Wait 0.6 }
Wait 2
CloseHub 'Calendar'; Wait 1; CloseHub 'Files'; Wait 1
Get-Process notepad | Select-Object -First 2 | Stop-Process; Wait 1
Start-Process $app -ArgumentList "--open calendar"; Wait 2
CloseHub; Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process
