. .\look\tools.ps1
Get-Date
Get-Process | Sort-Object CPU -Descending | Select-Object -First 25 Id, ProcessName, CPU, @{n='MB';e={[int]($_.WorkingSet64/1MB)}}, StartTime | Format-Table -AutoSize | Out-String -Width 200
Get-ChildItem D:\*.txt | % { "== $($_.FullName) $($_.Length)"; Get-Content $_.FullName -Tail 25 }
Shot 2-state; Names "now"
