. .\look\nvda.ps1
StartHome 'home'
Problems 'home'
GetNvda
Get-ChildItem $nvda | Select-Object -First 30 | Format-Table Name, Length
