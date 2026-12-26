. .\look\tools.ps1
$app = App; CloseHub
[Win]::Keys(0x5B); Wait 1.5; [Win]::Click(1190, 411); Wait 1.5; [Win]::Move(960, 700)
1..3 | % { [Win]::Wheel(-600); Wait 1 }
[Win]::Click(797, 719); Wait 1.5; [Win]::Move(960, 700); [Win]::Wheel(-240); Wait 1
[Win]::Right(780, 882); Wait 1.5; [Win]::Click(860, 766); Wait 2; [Win]::Move(1000, 768); Wait 0.5; [Win]::Move(1030, 770); Wait 0.7; [Win]::Click(1032, 770); Wait 2; Shot 32-pinned 70
[Win]::Keys(0x1B); Wait 0.5; [Win]::Keys(0x1B); Wait 1; [Win]::Click(400, 600); Wait 0.5; Bar; Strip 32-taskbar
ClickButton 'Photos'; Wait 3; Names 'from the pin'; Strip 32-open; Bar; CloseHub
