. .\look\tools.ps1
git config rebase.autoStash true
$env:HOMEHUB_SIGN_IN = 'alice:123'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--pretend-weather','--data','D:\home','--no-photo-search','--no-photo-reading' -RedirectStandardOutput D:\home-.txt -RedirectStandardError D:\home--errors.txt
# The window of the runner is in the way.
Get-Process WindowsTerminal -ErrorAction SilentlyContinue | % { $_.MainWindowHandle }
[Win]::Keys(0x5B, 0x4D); Wait 60
[Win]::List()
Shot 1-minimized
Get-Content D:\home-.txt -Tail 20
