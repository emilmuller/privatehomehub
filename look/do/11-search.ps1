. .\look\tools.ps1
$env:HOMEHUB_APP_DATA = "$env:RUNNER_TEMP\app"
Start-Process "$PWD\target\debug\homehub.exe" -ArgumentList '--search'; Wait 3; Names 'search'
Keys 'judo'; Wait 3; Shot 11-search; Keys '{ESC}'; Wait 1; Names 'closed'
Start-Process "$PWD\target\debug\homehub.exe" -ArgumentList '--new calendar'; Wait 4; Shot 11-event; "--- event"; Says '' 'vent'
