. .\look\tools.ps1
Get-Process homehub | % { [Win]::CloseAll($_.Id, 'Another question - Assistant') }; Wait 1.5
[Win]::Click(1100, 142); Wait 1
Press 'People' 'Private Home Hub'; Wait 4; Shot 19-people
Names 'people'; "--- what it says"; Says 'Hansen'; Says '' 'People'
