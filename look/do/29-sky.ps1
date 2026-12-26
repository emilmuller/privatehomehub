. .\look\tools.ps1
Page 'calendar'; Wait 1; Says 'eminid' 'Calendar'
$name = ((Says 'eminid' 'Calendar') -split "`n" | ? { $_ -match '"(.*)"' } | % { $matches[1] } | Select-Object -First 1); "name: $name"
Press $name 'Calendar'; Wait 4; Shot 29-sky; Names 'sky'
