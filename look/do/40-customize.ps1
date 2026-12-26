. .\look\tools.ps1
Page 'customize'; Wait 2; Shot 40-customize; Says '' 'ustomize'
Press 'Feature requests' 'ustomize'; Wait 2; Shot 40-requests; Says '' 'ustomize'
Page 'homes'; Wait 2; Shot 40-homes; Says '' 'omes'
Select-String -Path "$env:RUNNER_TEMP\home.txt" -Pattern 'WARN|ERROR' | Select-Object -Last 20 | % { $_.Line }
