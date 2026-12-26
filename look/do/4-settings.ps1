. .\look\tools.ps1
$env:HOMEHUB_APP_DATA = "$env:RUNNER_TEMP\app"
$app = "$PWD\target\debug\homehub.exe"
foreach ($page in 'connections','calls','calendar-settings','mail-settings','map-settings','activity','assistant-may','ai-computers','backups','export','widgets') {
  Open "--open $page"; Wait 4; Shot "4-$page" 70
}
Names 'open'
Get-Content "$env:RUNNER_TEMP\app.txt" -Tail 10
