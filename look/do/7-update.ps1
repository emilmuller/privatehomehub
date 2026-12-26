. .\look\tools.ps1
# The same way as an update: another copy takes the place of the one that runs.
$app = App; & $app --open messages; Wait 3
.\target\debug\homehub.exe --install; Wait 10
Names 'updated'; Get-Process homehub | Format-Table Id, Path, StartTime; CloseHub; Wait 2; Strip 7-updated; Bar
$b = [Bar]::Buttons() | ? { $_.Name -like 'Messages*' } | Select-Object -First 1; "pin: $b"
[Win]::Click([int](($b.L + $b.Right) / 2), [int](($b.T + $b.B) / 2)); Wait 3; Names 'from the pin after the update'; Strip 7-again
'--- and after Explorer has started again'
Get-Process explorer | Stop-Process; Wait 6
if (!(Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer }; Wait 8
CloseHub; Wait 2; Strip 7-explorer; Bar
$b = [Bar]::Buttons() | ? { $_.Name -like 'Messages*' } | Select-Object -First 1; "pin: $b"
[Win]::Click([int](($b.L + $b.Right) / 2), [int](($b.T + $b.B) / 2)); Wait 3; Names 'from the pin after that'; Strip 7-last
