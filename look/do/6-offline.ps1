. .\look\tools.ps1
Page 'calendar'; Wait 2
"home: $((Get-Process homehub-test-home).Id)"
Stop-Process -Name homehub-test-home -Force; Wait 12; Shot 6-gone-calendar
Page 'mail'; Wait 3; Shot 6-gone-mail
Page 'photos'; Wait 3; Shot 6-gone-photos
Log 25
