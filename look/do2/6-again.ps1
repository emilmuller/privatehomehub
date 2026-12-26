. .\look\tools.ps1
$env:HOMEHUB_APP_DATA = 'D:\appdata'
Get-Process homehub | Format-Table Id, StartTime, WorkingSet64, CPU
$one = Start-Process -PassThru -FilePath .\target\debug\homehub.exe; Wait 4; "ended: $($one.HasExited)"
[Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Names "again"; Shot 6-a-again
$f = [Win]::Front(); "front $f"
[Win]::Click($f[0] + 166, $f[1] + 660); Wait 0.3; Shot 6-b-adding; Wait 2; Shot 6-c-added; Names "added"
[Win]::Click(300, 800); Wait 1.5; Names "clicked the desktop"; Shot 6-d-desktop
Get-Process homehub | Format-Table Id, StartTime, WorkingSet64, CPU
