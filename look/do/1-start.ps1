. .\look\tools.ps1
# The names of windows on the taskbar, as many people have it. What Explorer starts gets the test account too.
Set-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced' TaskbarGlomLevel 2
[Environment]::SetEnvironmentVariable('HOMEHUB_SIGN_IN', 'alice:123', 'User')
[Environment]::SetEnvironmentVariable('HOMEHUB_MARK', 'off', 'User')
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_MARK = 'off'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--pretend-weather','--data','D:\home','--no-photo-search','--no-photo-reading' -RedirectStandardOutput look\out\home.txt -RedirectStandardError look\out\home-errors.txt
Get-Process explorer | Stop-Process; Wait 6
if (!(Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer }
[Win]::Keys(0x5B, 0x4D); Wait 50
Bar; Shot 1-ready
Get-Content look\out\home.txt -Tail 6
