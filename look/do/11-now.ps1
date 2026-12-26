. .\look\tools.ps1
Get-Process homehub*, postgres -ErrorAction SilentlyContinue | Select-Object Name, Id, StartTime, CPU | Format-Table | Out-String
Get-Content D:\home-.txt -Tail 12
"--- errors"; Get-Content D:\home--errors.txt -Tail 12
[Win]::Click(345, 549); Wait 5; Shot 11-page; Names "page"
