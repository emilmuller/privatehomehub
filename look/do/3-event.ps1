. .\look\tools.ps1
Get-Content "$env:RUNNER_TEMP\home.txt" -Tail 5
Type '^k'; Wait 2; Type 'Boiler service'; Wait 4; Shot 3-search; Says '' ''
Type '{ENTER}'; Wait 6; Shot 3-event; Names 'event'
Says '' 'Calendar'
Log
