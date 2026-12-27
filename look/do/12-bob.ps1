. .\look\tools.ps1
As 'bob'; Wait 20; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 2; Shot 12-app; Names 'started'
Page 'people'; Wait 8; Press 'Emma Berg' 'People'; Wait 4; Shot 12-emma; "--- what the page says"; Says '' 'People'
[Win]::Wheel(-700); Wait 1.5; Shot 12-emma-2; [Win]::Wheel(-700); Wait 1.5; Shot 12-emma-3
Log
