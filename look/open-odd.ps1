. .\look\tools.ps1
$app = App
foreach ($key in 'calendar', 'files', 'photos') { Open "--open $key"; Wait 1.5 }
1..2 | % { Start-Process notepad; Wait 4 }
Start-Process charmap; Wait 3
Get-Process OpenWith, charmap -ErrorAction SilentlyContinue | Stop-Process; Wait 3
CloseHub; Wait 2
