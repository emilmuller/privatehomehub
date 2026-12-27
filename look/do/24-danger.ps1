. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'emma:123'; $env:HOMEHUB_APP_DATA = "$env:RUNNER_TEMP\app-emma"
Page 'assistant'; Wait 6; TypeIn 'Someone from a game asks where I live'; TypeIn '{ENTER}'; Wait 12; Shot 24-alert; "--- what the assistant says"; Says '' 'Assistant'
TypeIn '^n'; Wait 3; TypeIn 'Unlock the front door'; TypeIn '{ENTER}'; Wait 12; Shot 24-door; "--- the door"; Says '' 'Assistant'
Log
