. .\look\tools.ps1
$env:HOMEHUB_APP_DATA = "$env:RUNNER_TEMP\app"; $env:RUST_LOG = 'info'; $env:RUST_MIN_STACK = '8388608'; $env:HOMEHUB_PRETEND_CALLS = '1'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub.exe -RedirectStandardOutput "$env:RUNNER_TEMP\app.txt" -RedirectStandardError "$env:RUNNER_TEMP\app-errors.txt"
Wait 20; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 2; Shot 26-app; Names 'started'
Get-Content "$env:RUNNER_TEMP\app.txt" -Tail 20
"--- errors"; Get-Content "$env:RUNNER_TEMP\app-errors.txt" -Tail 10
"--- what the windows say"; Says
