. .\look\tools.ps1
$app = App; CloseHub
[Win]::Keys(0x5B); Wait 1.5; [Win]::Click(1190, 411); Wait 1.5; [Win]::Move(960, 700)
1..3 | % { [Win]::Wheel(-600); Wait 1 }
[Win]::Click(797, 719); Wait 1.5; [Win]::Move(960, 700); [Win]::Wheel(-240); Wait 1
[Win]::Right(780, 882); Wait 1.5; Shot 48-menu 70; [Win]::Keys(0x28); Wait 0.4; Shot 48-down 60; [Win]::Keys(0x27); Wait 1; Shot 48-more 70; [Win]::Keys(0x0D); Wait 2; Shot 48-pinned 70
[Win]::Keys(0x1B); Wait 0.5; [Win]::Keys(0x1B); Wait 1; [Win]::Click(400, 600); Wait 0.5; Bar; Strip 48-taskbar
Get-Process SystemSettings -ErrorAction SilentlyContinue | Stop-Process
ClickButton 'Photos'; Wait 3; Names 'from the pin'; Strip 48-open; Bar; CloseHub
