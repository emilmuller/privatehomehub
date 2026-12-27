. .\look\tools.ps1
# An event starts soon. The hub's own window says so below its page, and the pill only comes above other programs.
App 'app' 'bob:123' 'assistant'; [Win]::Keys(0x5B, 0x26); Wait 3
Shows 'Coffee with Alice, ' 20; Shot 4-line 92; Says 'Coffee with Alice'; Names 'with the hub in front'
Start-Process notepad; Wait 4; Shot 4-pill 92; Names 'with another program in front'
Get-Process notepad | Stop-Process -Force; Wait 1; PressLike 'New chat'; Wait 2; Shot 4-back 92; Names 'back in the hub'
