. .\look\tools.ps1
$app = App
& $app --quit; Wait 4; "running after quit: $(@(Get-Process homehub -ErrorAction SilentlyContinue).Count)"; Bar
$clock = [Diagnostics.Stopwatch]::StartNew()
& $app --open messages
1..10 | % { Wait 0.7; "$([int]$clock.ElapsedMilliseconds) ms"; Names 'cold' }
Shot 4-messages; Bar
& $app --open weather; Wait 3; Names 'and weather'; Get-Process homehub | Format-Table Id, StartTime
CloseHub; Wait 3; Names 'all closed'; "still running: $(@(Get-Process homehub -ErrorAction SilentlyContinue).Count)"; Shot 4-closed
