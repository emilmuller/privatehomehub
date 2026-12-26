. .\look\tools.ps1
$t = "$env:RUNNER_TEMP"
$env:HOMEHUB_POSTGRES_PROGRAMS = "$t\postgres"
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_APP_DATA = "$t\appdata"; $env:RUST_LOG = 'info,hub_wallpaper=debug'; $env:HUB_GLASS = '1'; $env:HUB_WALLPAPER_MOVES = '1'
[Win]::Keys(0x1B); [Win]::Keys(0x1B)
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--pretend-weather','--data',"$t\home",'--no-photo-search','--no-photo-reading' -RedirectStandardOutput "$t\home.txt" -RedirectStandardError "$t\home-errors.txt"
[Win]::Keys(0x5B, 0x4D); Wait 75
Get-Content "$t\home.txt" -Tail 12; Get-Content "$t\home-errors.txt" -Tail 12
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput "$t\app.txt" -RedirectStandardError "$t\app-errors.txt"
Wait 25; Shot 14-a-started; Names "started"
Start-Process -FilePath .\target\debug\homehub.exe -ArgumentList '--open','background'
Wait 8; Shot 14-b-page; Names "page"
[Bar]::Find("Desktop wallpaper", $false)
Get-ChildItem "$t\appdata" -Recurse -Depth 3 | % { $_.FullName } | select -First 40
Get-Content "$t\app.txt" -Tail 25; Get-Content "$t\app-errors.txt" -Tail 15
