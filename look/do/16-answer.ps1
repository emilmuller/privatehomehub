. .\look\tools.ps1
$env:HOMEHUB_APP_DATA = "$env:RUNNER_TEMP\alice"
Says '' 'Bob Berg' | Select-Object -First 20
Press 'Leave call' 'Bob Berg'; Press 'Close' 'Bob Berg'; Wait 3
Start-Process "$PWD\target\debug\homehub.exe" -ArgumentList '--open messages'; Wait 3
Press 'Voice call' 'Messages'; Wait 3; Shot 16-rings; [Win]::Click(1858, 958); Wait 5; Shot 16-talk; Names 'they talk' | Select-Object -First 6
"--- names"; Says '' 'Alice Berg' | Select-Object -First 30
Press 'Share screen' 'Alice Berg'; Wait 3; Shot 16-share
Press 'Leave call' 'Alice Berg'; Press 'Leave call' 'Bob Berg'; Wait 3; Shot 16-over; Names 'it is over' | Select-Object -First 6
