# What a script that doesn't end looks like.
param($script)
. .\look\tools.ps1
Shot "$script-stuck"
Get-Process homehub, powershell, explorer, notepad -ErrorAction SilentlyContinue | Format-Table Id, ProcessName, Responding, CPU, StartTime, MainWindowTitle
Names 'stuck'
