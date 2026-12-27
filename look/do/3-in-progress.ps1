. .\look\tools.ps1
Press 'In progress'; Wait 3; Shot 3-in-progress 92; Texts
PressLike 'Things to do'; Wait 3; Shot 3-chosen 92
Keys 'And something for the evenings?{ENTER}'; Shows 'take that into account' 20; Wait 2; Shot 3-after 92
Log 10
$look = "$env:RUNNER_TEMP\app\look.json"; Get-Content $look
(Get-Content $look -Raw) -replace '"appearance": "[a-z]*"', '"appearance": "dark"' | Set-Content $look -Encoding ascii
App 'app' 'bob:123' 'assistant'
Keys 'Plan a week in Bergen{ENTER}'; Shows 'Places to stay' 40; Press 'Show helpers'; Wait 25; Shot 3-dark 92
