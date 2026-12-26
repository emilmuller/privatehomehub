. .\look\tools.ps1
[Win]::Keys(0x5B); Wait 1.5; [Win]::Click(1190, 411); Wait 1.5; [Win]::Move(960, 700)
1..3 | % { [Win]::Wheel(-600); Wait 1 }
[Win]::Click(797, 719); Wait 1.5; [Win]::Move(960, 700); [Win]::Wheel(-240); Wait 1
[Win]::Right(780, 882); Wait 1.5; Shot 20-menu; [Win]::Keys(0x1B); Wait 0.5; [Win]::Keys(0x1B); Wait 0.5; [Win]::Keys(0x1B)
