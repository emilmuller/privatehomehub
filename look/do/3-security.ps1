. .\look\tools.ps1
Page 'security'; Wait 6; Shot 3-security; Texts
Press 'Create code'; Wait 3; Shot 3-code; "--- code"; Texts
Press 'Copy code'; Wait 1; Get-Clipboard | Set-Content "$env:RUNNER_TEMP\code.txt"
Press 'Print'; Wait 12; Shot 3-print; Names 'printing'
Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force; Wait 2
"files: $((Get-ChildItem "$env:TEMP\homehub-open-*" -Recurse -File -ErrorAction SilentlyContinue).FullName)"
Press 'Done'; Wait 2; Shot 3-has-code
Press 'Add contact'; Wait 3; Shot 3-contact; "--- contact"; Texts
Press 'Add'; Wait 3; Shot 3-added; "--- added"; Texts
"files: $((Get-ChildItem "$env:TEMP\homehub-open-*" -Recurse -File -ErrorAction SilentlyContinue).FullName)"
Log 10
