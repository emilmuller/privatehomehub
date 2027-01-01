Get-Content D:\home1b.txt -TotalCount 30; "--- errors"; $all = Get-Content D:\home1b-errors.txt; $i = ($all | Select-String -Pattern '^Error' | Select-Object -First 1).LineNumber; "line $i of $($all.Count)"; $all[([Math]::Max(0,$i-15))..($i+12)]
netstat -ano | Select-String "LISTENING" | Select-String "47\d\d\d"
