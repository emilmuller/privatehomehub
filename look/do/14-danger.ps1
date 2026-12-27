. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'emma:123'; $env:HOMEHUB_APP_DATA = "$env:RUNNER_TEMP\app-emma"
Page 'assistant'; Wait 6; Shot 14-assistant; Type 'Someone from a game asks where I live'; Type '{ENTER}'; Wait 12; Shot 14-alert; "--- what the assistant says"; Says '' 'Assistant'
Page 'assistant'; Wait 3; Type '^n'; Wait 2; Type 'Unlock the front door'; Type '{ENTER}'; Wait 12; Shot 14-door; "--- the door"; Says '' 'Assistant'
Log
