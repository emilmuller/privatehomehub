. .\look\tools.ps1
Says 'emove' ''
$at = [Hub]::At('Warranty.txt', ''); "Warranty.txt at $at"
if ($at) { [Win]::Move($at[0], $at[1]); Wait 1; Shot 14-over; Says 'emove' ''; [Win]::Right($at[0], $at[1]); Wait 2; Shot 14-right; Says '' '' }
Log
