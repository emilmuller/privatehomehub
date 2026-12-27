. .\look\tools.ps1
Get-ChildItem "$env:RUNNER_TEMP\app-*" -Directory | Remove-Item -Recurse -Force
As 'emma'; Wait 22; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS')
Page 'messages'; Wait 6; Press "Ida's recital" 'Messages'; Wait 3; Shot 33-locked; "--- the locked chat"; Says '' 'Messages'
Press 'Ask again' 'Messages'; Wait 3; Shot 33-asked; Says '' 'Messages'
Page 'assistant'; Wait 6; TypeIn 'Unlock the front door'; TypeIn '{ENTER}'; Wait 10; Shot 33-door
Press 'New chat' 'Assistant'; Wait 2; TypeIn 'Someone from a game asks where I live'; TypeIn '{ENTER}'; Wait 10; Shot 33-alert
Log
