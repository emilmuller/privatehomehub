. .\look\tools.ps1
Get-Process OpenWith, charmap, notepad -ErrorAction SilentlyContinue | Stop-Process
Start-Process .\target\debug\homehub.exe -ArgumentList '--install'; Wait 10; CloseHub
Stop-Process -Id (Hub).Id -Force; Wait 1; $app = App; Open '--quiet'; Wait 8; Running; Strip 11-installed
