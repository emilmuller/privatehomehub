. .\look\tools.ps1
Start-Process explorer "D:\"; Wait 4; [Win]::Keys(0x5B, 0x26); Wait 1.5; Names "explorer"; Shot 5-a-explorer
[Win]::Keys(0x5B, 0x44); Wait 2; Names "show desktop"; Shot 5-b-show-desktop
[Win]::Keys(0x5B, 0x44); Wait 2; Names "back"; Shot 5-c-back
[Win]::Keys(0x12, 0x73); Wait 1.5; Shot 5-d-closed
