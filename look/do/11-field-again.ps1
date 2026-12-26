. .\look\tools.ps1
$app = App
CloseHub; Get-Process OpenWith -ErrorAction SilentlyContinue | Stop-Process; Wait 2
'--- notifications may come up'; [Win]::Keys(0x5B, 0x4E); Wait 2; [Bar]::NotOnBar = $true; [Bar]::Find('disturb', $true); [Bar]::NotOnBar = $false; Wait 1; Shot 11-disturb 60; [Win]::Keys(0x1B); Wait 1
$other = Start-Process powershell -WindowStyle Hidden -PassThru -ArgumentList '-ExecutionPolicy','Bypass','-File','look\open-more.ps1' -RedirectStandardOutput "$out\open-more.txt" -RedirectStandardError "$out\open-more-errors.txt"
[Bar]::Listen(28)
Strip 11-end; Bar
