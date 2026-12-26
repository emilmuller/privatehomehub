. .\look\tools.ps1
$env:HOMEHUB_APP_DATA = 'D:\appdata'
Get-Process homehub | Format-Table Id, StartTime, WorkingSet64, CPU
$one = Start-Process -PassThru -FilePath .\target\debug\homehub.exe; Wait 4; "ended: $($one.HasExited)"
Names "again"; Shot 6-a-again
[Win]::Click(300, 700); Wait 1.5; Names "clicked the desktop"; Shot 6-b-desktop
Get-Process homehub | Format-Table Id, StartTime, WorkingSet64, CPU
