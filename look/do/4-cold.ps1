. .\look\tools.ps1
$app = App
Open '--quit'; Wait 4; Running; Bar
$clock = [Diagnostics.Stopwatch]::StartNew()
Open '--open messages'
1..10 | % { Wait 0.6; "$([int]$clock.ElapsedMilliseconds) ms"; Names 'cold' }
Shot 4-messages; Bar
Open '--open weather'; Wait 3; Names 'and weather'; Get-Process homehub | Format-Table Id, StartTime
CloseHub; Wait 3; Names 'all closed'; Running; Shot 4-closed
