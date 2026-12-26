. .\look\tools.ps1
$app = App
function Hidden($file, $more) { Start-Process powershell -WindowStyle Hidden -PassThru -ArgumentList (@('-ExecutionPolicy', 'Bypass', '-File', $file) + $more) }
'--- an icon beside the clock'; $icon = Hidden 'look\icon.ps1' 8; [Bar]::Watch(20)
'--- something without a program'; $odd = Hidden 'look\open-odd.ps1' @(); [Bar]::Watch(32)
Open '--open assistant'; Wait 5; Shot 4-assistant 75; Names 'the assistant'
