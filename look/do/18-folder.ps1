. .\look\tools.ps1
[Win]::Keys(0x5B); Wait 1.5; [Win]::Click(1190, 411); Wait 1.5; [Win]::Move(960, 700)
1..3 | % { [Win]::Wheel(-600); Wait 1 }
[Win]::Click(797, 719); Wait 1.5; Shot 18-folder; [Win]::Move(960, 700); [Win]::Wheel(-240); Wait 1; Shot 18-folder-2
[Win]::Keys(0x1B); Wait 1
[Win]::Keys(0x5B, 0x4E); Wait 2; [Win]::Keys(0x20); Wait 1.5; Shot 18-disturb 70; [Win]::Keys(0x1B)
