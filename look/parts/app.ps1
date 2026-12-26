. .\look\tools.ps1
$t = "$env:RUNNER_TEMP"
$env:HOMEHUB_POSTGRES_PROGRAMS = "$t\home-program\postgres"
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_APP_DATA = "$t\appdata"; $env:RUST_LOG = 'info,hub_wallpaper=debug'; $env:HUB_GLASS = '1'; $env:HUB_WALLPAPER_MOVES = '1'; $env:HOMEHUB_MARK = 'off'
Get-Process | ? { $_.ProcessName -match 'OpenWith|notepad|SystemProperties' } | Stop-Process -Force
Start-Process -WindowStyle Hidden -FilePath "$t\home-program\homehub-test-home.exe" -ArgumentList '--pretend-weather','--data',"$t\home",'--no-photo-search','--no-photo-reading' -RedirectStandardOutput "$t\home.txt" -RedirectStandardError "$t\home-errors.txt"
[Win]::Keys(0x5B, 0x4D); Wait 90
Get-Content "$t\home-errors.txt" -Tail 4 | % { $_.Substring(0, [Math]::Min(200, $_.Length)) }
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput "$t\app.txt" -RedirectStandardError "$t\app-errors.txt"
Wait 25; Shot 2-a-started; Names "started"
Start-Process -FilePath .\target\debug\homehub.exe -ArgumentList '--open','background'
Wait 8; Shot 2-b-page; Names "page"
$s = [Win]::Rect("Settings"); "settings $s"
[Win]::Click($s[0] + 605, $s[1] + 200); Wait 1
Get-ChildItem "$t\appdata\accounts" | % { $_.FullName }
Get-Content "$t\app.txt" -Tail 25; Get-Content "$t\app-errors.txt" -Tail 15
