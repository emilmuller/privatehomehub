. .\look\tools.ps1
Get-NetTCPConnection -LocalPort 7482,7483,7484,7492 -ErrorAction SilentlyContinue | % { "$($_.LocalAddress):$($_.LocalPort) $($_.State) $($_.OwningProcess) $((Get-Process -Id $_.OwningProcess).ProcessName)" }
"--- running"; Get-Process | ? { $_.ProcessName -match 'homehub|postgres' } | Group-Object ProcessName | % { "$($_.Name) $($_.Count)" }
"--- held back by Windows"; netsh int ipv4 show excludedportrange protocol=tcp
"--- the first lines"; Get-Content "$env:RUNNER_TEMP\home-errors.txt" -TotalCount 12
"--- not about models"; Get-Content "$env:RUNNER_TEMP\home-errors.txt" | ? { $_ -notmatch 'Asked a model' } | Select-Object -Last 40
"--- out"; Get-Content "$env:RUNNER_TEMP\home.txt"
