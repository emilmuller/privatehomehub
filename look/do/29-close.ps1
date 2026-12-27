. .\look\tools.ps1
Get-Process homehub, homehub-test-home, postgres -ErrorAction SilentlyContinue | Stop-Process -Force; Wait 3
"$(@(Get-Process homehub, homehub-test-home, postgres -ErrorAction SilentlyContinue).Count) still run"
