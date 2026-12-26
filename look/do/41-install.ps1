. .\look\tools.ps1
[Environment]::SetEnvironmentVariable('HOMEHUB_SIGN_IN', 'alice:123', 'User'); [Environment]::SetEnvironmentVariable('HOMEHUB_MARK', 'off', 'User')
Get-Process OpenWith -ErrorAction SilentlyContinue | Stop-Process
Start-Process .\target\debug\homehub.exe -ArgumentList '--install'; Wait 10; CloseHub; [Win]::Keys(0x1B); Wait 1
# Who reads the notifications here wants all of it.
$mine = Get-ChildItem "$env:LOCALAPPDATA\PrivateHomeHub\test-app\accounts" -Directory; "accounts: $($mine.Name)"
$mine | % { Set-Content "$($_.FullName)\notifications.json" '{"off":[],"reveals":"everything"}' -Encoding ascii }
Stop-Process -Id (Hub).Id -Force; Wait 1; $app = App; Open '--quiet'; Wait 8; Running; Strip 41-installed
