. .\look\tools.ps1
git config rebase.autoStash true
$env:HOMEHUB_SIGN_IN = 'bob:123'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--friends','--pretend-weather','--data','D:\home','--no-photo-search','--no-photo-reading' -RedirectStandardOutput D:\home-.txt -RedirectStandardError D:\home--errors.txt
[Win]::Keys(0x5B, 0x4D); Wait 60
[Win]::List()
Get-Content D:\home-.txt -Tail 12
