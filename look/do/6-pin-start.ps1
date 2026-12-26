. .\look\tools.ps1
[Win]::Keys(0x5B); Wait 2; Shot 6-start
[System.Windows.Forms.SendKeys]::SendWait('Weather'); Wait 4; Shot 6-search
[Bar]::Find('Weather', $false)
