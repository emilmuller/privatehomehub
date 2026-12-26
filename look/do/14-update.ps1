. .\look\tools.ps1
# The same way as an update: another copy takes the place of the one that runs.
$app = App; Open '--open messages'; Wait 3
Start-Process .\target\debug\homehub.exe -ArgumentList '--install'; Wait 10
Names 'updated'; Get-Process homehub | Format-Table Id, Path, StartTime; CloseHub; Wait 2; Strip 14-updated; Bar
ClickButton 'Messages'; Wait 3; Names 'from the pin after the update'; Strip 14-again
'--- and after Explorer has started again'
Get-Process explorer | Stop-Process; Wait 6
if (!(Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer }; Wait 8
CloseHub; Wait 2; Strip 14-explorer; Bar
ClickButton 'Messages'; Wait 3; Names 'from the pin after that'; Strip 14-last; CloseHub
