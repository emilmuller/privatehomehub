. .\look\tools.ps1
$app = App
[Win]::Keys(0x5B); Wait 2; Shot 6-start
[System.Windows.Forms.SendKeys]::SendWait('Weather'); Wait 4; Shot 6-search
[Bar]::Find('Weather', $false)
[Bar]::Find('Pin to taskbar', $true); Wait 2; Shot 6-pinned; [Win]::Keys(0x1B); Wait 1; [Win]::Keys(0x1B); Wait 1
Bar
ClickButton 'Weather'; Wait 3; Names 'weather from the pin'; Strip 6-weather; Bar; CloseHub
