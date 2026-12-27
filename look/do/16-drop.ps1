. .\look\tools.ps1
# A file from the Explorer of Windows, dropped on the event.
Start-Process explorer.exe "$env:USERPROFILE\Documents"; Wait 5
(New-Object -ComObject Shell.Application).Windows() | % { $_.Left = 0; $_.Top = 250; $_.Width = 570; $_.Height = 600 }
Wait 2; Names 'explorer'
$found = [Bar]::Find('Boiler photo', $false); $found
if ($found -match 'at (\d+),(\d+) (\d+)x(\d+)') {
  $x = [int]$matches[1] + 40; $y = [int]$matches[2] + [int]([int]$matches[4] / 2)
  [Win]::Down($x, $y); [Win]::Glide($x, $y, $x + 60, $y + 10, 10); [Win]::Glide($x + 60, $y + 10, 1190, 470, 40); Wait 0.7; Shot 16-over
  [Win]::Up(); Wait 1; Shot 16-dropped; Wait 5; Shot 16-attached
}
Says 'Boiler photo' ''
Log
