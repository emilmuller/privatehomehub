. .\look\tools.ps1
[Win]::Click(92, 416); Wait 3; Shot 4-instructions
[Win]::Move(720, 700); 1..12 | % { [Win]::Wheel(-240); Wait 0.05 }; Wait 1.5; Shot 4-below
