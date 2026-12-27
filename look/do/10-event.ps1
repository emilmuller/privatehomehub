. .\look\tools.ps1
Get-Content "$env:RUNNER_TEMP\home.txt" -Tail 5
Keys '^k'; Wait 2; Keys 'Boiler service'; Wait 4; Shot 10-search; 
Keys '{ENTER}'; Wait 6; Shot 10-event; Names 'event'
Says '' 'Calendar'
Log
