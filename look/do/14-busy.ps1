. .\look\tools.ps1
$app = App
function State($what) { $h = Hub; "$what`: responds $($h.Responding), field $([Bar]::Field())" }
function Hidden($file, $more) { Start-Process powershell -WindowStyle Hidden -PassThru -ArgumentList (@('-ExecutionPolicy', 'Bypass', '-File', $file) + $more) }
CloseHub; Wait 1; Open '--open assistant'; Wait 5; $r = [Win]::Rect('Assistant')
# The taskbar changes while the dialog is open and shows other folders.
foreach ($round in 1..4) {
  [Win]::Click($r[0] + 391, $r[1] + 403); Wait 1; [Win]::Keys(0x26); Wait 0.3; [Win]::Keys(0x0D); $icon = Hidden 'look\icon.ps1' 5; Wait 2
  foreach ($place in 'C:\Windows', 'C:\Program Files', 'C:\Windows\System32') { [Win]::Keys(0x12, 0x44); Wait 0.3; [System.Windows.Forms.SendKeys]::SendWait($place + '{ENTER}'); Wait 1; State $place }
  if ($round -eq 4) { Shot 14-dialog 75 }
  [Win]::Keys(0x1B); Wait 0.3; [Win]::Keys(0x1B); Wait 1; State "round $round closed"
}
# Still takes what someone writes.
[Win]::Click($r[0] + 600, $r[1] + 403); Wait 0.5; [System.Windows.Forms.SendKeys]::SendWait('Still here'); Wait 1; Shot 14-after 75; Names 'after all of it'
