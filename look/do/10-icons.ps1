. .\look\tools.ps1
$app = App
foreach ($key in 'messages', 'calendar', 'photos', 'files', 'mail', 'weather', 'map', 'wiki', 'settings') { Open "--open $key"; Wait 1.5 }
Wait 2; Shot 10-windows; Strip 10-taskbar; Bar
[Win]::Hold(0x12); [Win]::Keys(0x09); Wait 1.5; Shot 10-alt-tab; [Win]::Keys(0x1B); [Win]::Let(0x12); Wait 1
[Win]::Keys(0x5B); Wait 2; [Bar]::Find('All apps', $true); [Bar]::Find('Show all', $true); Wait 2; Shot 10-all-apps; [Win]::Keys(0x1B)
CloseHub
