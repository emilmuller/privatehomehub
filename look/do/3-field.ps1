. .\look\tools.ps1
$app = App; "app: $app"; Bar
$other = Start-Process powershell -WindowStyle Hidden -PassThru -ArgumentList '-ExecutionPolicy','Bypass','-File','look\open-close.ps1' -RedirectStandardOutput "$out\open-close.txt" -RedirectStandardError "$out\open-close-errors.txt"
Wait 6; Strip 3-some
[Bar]::Watch(24)
Strip 3-end; Names 'after'; Bar
$f = [Bar]::Field(); if (!$f) { 'no field'; exit }
$x = [int](($f[0] + $f[2]) / 2); $y = [int](($f[1] + $f[3]) / 2)
'--- a click on the field'; [Win]::Click($x, $y); Wait 1.5; Names 'open'; Shot 3-panel
'--- a second one'; [Win]::Click($x, $y); Wait 1.2; Names 'closed'
'--- and a third'; [Win]::Click($x, $y); Wait 1.5; Names 'open again'; [Win]::Keys(0x1B); Wait 1
[Win]::Right($x, $y); Wait 1.5; Shot 3-menu; [Win]::Keys(0x1B)
