. .\look\tools.ps1
Start-Process .\target\debug\homehub.exe -ArgumentList '--install'; Wait 10; CloseHub; [Win]::Keys(0x1B); Wait 1; Bar; Strip 29-installed
