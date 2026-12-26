. .\look\tools.ps1
$env:HOMEHUB_APP_DATA = "$env:RUNNER_TEMP\app"; $env:RUST_LOG = 'info'; $env:RUST_MIN_STACK = '8388608'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub.exe -RedirectStandardOutput "$env:RUNNER_TEMP\app.txt" -RedirectStandardError "$env:RUNNER_TEMP\app-errors.txt"
Wait 15
Press 'Settings' 'Private Home Hub'; Wait 4; Press 'Customize' 'Settings'; Wait 3
Press 'Options for Plants' 'Settings'; Wait 1.5; Shot 23-options
Names 'options'; "--- what it says"; Says 'Plants'; Says 'Delete'; Says 'Lent'
