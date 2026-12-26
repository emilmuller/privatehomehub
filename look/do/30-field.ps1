. .\look\tools.ps1
$app = App
Get-Process OpenWith -ErrorAction SilentlyContinue | Stop-Process; Wait 2
$other = Start-Process powershell -WindowStyle Hidden -PassThru -ArgumentList '-ExecutionPolicy','Bypass','-File','look\open-odd.ps1' -RedirectStandardOutput "$out\open-odd.txt"
[Bar]::Watch(32)
Strip 30-end
$cpu = (Hub).CPU; Wait 20; "seconds of the processor in 20 s of rest: $((Hub).CPU - $cpu)"
