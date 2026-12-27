Get-Date
Get-Process homehub*, postgres* -ErrorAction SilentlyContinue | Format-Table Id, ProcessName, CPU, StartTime -AutoSize | Out-String -Width 160
foreach ($f in 'D:\home-.txt', 'D:\home--errors.txt', 'D:\app--errors.txt') { "== $f"; Get-Content $f -Tail 25 }
Get-WinEvent -FilterHashtable @{LogName='Application'; StartTime=(Get-Date).AddMinutes(-15); Level=1,2} -ErrorAction SilentlyContinue | Select-Object -First 5 TimeCreated, Message | Format-List | Out-String -Width 200
