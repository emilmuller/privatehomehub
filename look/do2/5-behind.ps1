. .\look\tools.ps1
Start-Process notepad; Wait 4; [Win]::Keys(0x5B, 0x26); Wait 1.5; Names "notepad"; Shot 5-a-notepad
[Win]::Keys(0x5B, 0x44); Wait 2; Names "show desktop"; Shot 5-b-show-desktop
[Win]::Keys(0x5B, 0x44); Wait 2; Names "back"; Shot 5-c-back
Get-Process notepad | Stop-Process; Wait 1; Shot 5-d-closed
