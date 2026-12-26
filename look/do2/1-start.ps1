. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'alice:123'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--pretend-weather','--data','D:\home','--no-photo-search','--no-photo-reading' -RedirectStandardOutput look\out2\home.txt -RedirectStandardError look\out2\home-errors.txt
# The window of the runner is in the way.
Get-Process WindowsTerminal -ErrorAction SilentlyContinue | % { $_.MainWindowHandle }
[Win]::Keys(0x5B, 0x4D); Wait 60
[Win]::List()
Shot 1-minimized
Get-Content look\out2\home.txt -Tail 20
