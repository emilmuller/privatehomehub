. .\look\tools.ps1
$b = [Bar]::Buttons() | ? { $_.Name -like 'Microsoft Edge - *' } | Select-Object -First 1; [Win]::Click([int](($b.L + $b.Right) / 2), [int](($b.T + $b.B) / 2))
Wait 2; Shot 10-album
[Win]::Click(1700, 850); Wait 4; Shot 10-photo
[System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Wait 1
[System.Windows.Forms.SendKeys]::SendWait('^{END}'); Wait 3; Shot 10-end
