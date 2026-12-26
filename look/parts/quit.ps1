. .\look\tools.ps1
. .\look\tree.ps1
$t = "$env:RUNNER_TEMP"
$env:HOMEHUB_APP_DATA = "$t\appdata"
Shot 6-a-before; "before: $((Get-Process homehub -ErrorAction SilentlyContinue | measure).Count)"
Start-Process -FilePath .\target\debug\homehub.exe -ArgumentList '--quit'; Wait 5; Shot 6-b-quit 92; [Tree]::Desktop()
"left: $((Get-Process homehub -ErrorAction SilentlyContinue | measure).Count)"
