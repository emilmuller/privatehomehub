. .\look\tools.ps1
Page 'appearance'; Wait 2; Shot 8-appearance; "--- appearance"; Says '' 'Settings'
Press 'Light'; Wait 3; Shot 8-light
foreach ($page in 'home','calendar','mail','messages','weather','map','people') { Page $page; Shot "8-$page" 70 }
Log
