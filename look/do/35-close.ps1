. .\look\tools.ps1
Get-Process homehub, homehub-test-home -ErrorAction SilentlyContinue | Stop-Process -Force; Wait 3; Running
