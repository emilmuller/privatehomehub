. .\look\tools.ps1
$app = App
function Hidden($file, $more) { Start-Process powershell -WindowStyle Hidden -PassThru -ArgumentList (@('-ExecutionPolicy', 'Bypass', '-File', $file) + $more) }
'--- an icon beside the clock'; $icon = Hidden 'look\icon.ps1' 8; [Bar]::Watch(20)
'--- something without a program'; $odd = Hidden 'look\open-odd.ps1' @(); [Bar]::Watch(32)

'--- another Explorer'; Get-Process explorer | Stop-Process; Wait 8; if (!(Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer; Wait 5 }
$icon = Hidden 'look\icon.ps1' 8; [Bar]::Watch(20); Strip 12-end
$cpu = (Hub).CPU; Wait 20; "seconds of the processor in 20 s of rest: $((Hub).CPU - $cpu)"
