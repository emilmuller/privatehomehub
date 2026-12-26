. .\look\tools.ps1
$env:HOMEHUB_APP_DATA = "$env:RUNNER_TEMP\app"
$app = "$PWD\target\debug\homehub.exe"
foreach ($page in 'home','calendar','mail','messages','photos','files','wiki','posts','people','map','weather','house','homes','assistant','attention') {
  Open "--open $page"; Wait 5; Shot "3-$page" 70
}
Names 'open'
"--- errors"; Get-Content "$env:RUNNER_TEMP\app-errors.txt" -Tail 20
Get-Content "$env:RUNNER_TEMP\app.txt" -Tail 30
