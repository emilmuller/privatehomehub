. .\look\tools.ps1
Get-Process homehub | % { [Win]::CloseAll($_.Id, 'Plants') }; Wait 1.5
[Win]::Click(1100, 142); Wait 2; Shot 15-launcher
Says '' 'Private Home Hub'
