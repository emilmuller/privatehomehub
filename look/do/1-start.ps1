. .\look\tools.ps1
# The names of windows on the taskbar, as many people have it. What Explorer starts gets the test account too.
Set-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced' TaskbarGlomLevel 2
[Environment]::SetEnvironmentVariable('HOMEHUB_SIGN_IN', 'alice:123', 'User')
[Environment]::SetEnvironmentVariable('HOMEHUB_MARK', 'off', 'User')
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_MARK = 'off'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--pretend-weather','--data',"$env:RUNNER_TEMP\home",'--no-photo-search','--no-photo-reading' -RedirectStandardOutput "$env:RUNNER_TEMP\home.txt" -RedirectStandardError "$env:RUNNER_TEMP\home-errors.txt"
Get-Process explorer | Stop-Process; Wait 6
if (!(Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer }
[Win]::Keys(0x5B, 0x4D); Wait 50
'--- notifications may come up'; [Win]::Keys(0x5B, 0x4E); Wait 2; Shot 1-center 60; [Bar]::Find('disturb', $true); Wait 1; Shot 1-disturb 60; [Win]::Keys(0x1B); Wait 1
Bar; Shot 1-ready
Get-Content "$env:RUNNER_TEMP\home.txt", "$env:RUNNER_TEMP\home-errors.txt" -Tail 6
