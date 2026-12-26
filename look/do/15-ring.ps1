. .\look\tools.ps1
$env:HOMEHUB_APP_DATA = "$env:RUNNER_TEMP\alice"; Start-Process "$PWD\target\debug\homehub.exe" -ArgumentList '--open messages'; Wait 3
Press 'Bob Berg' 'Messages'; Wait 3; Shot 15-chat; Press 'Video call' 'Messages'; Wait 1
Press 'Call' 'Messages'; Wait 1; Press 'Video call' ''; Wait 5; Shot 15-ring; Names 'it rings' | Select-Object -First 6
"--- names"; Says '' 'Call'
