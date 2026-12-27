. .\look\tools.ps1
$app = App
function State($what) { $h = Hub; $d = [Win]::Rect('Select a folder'); "$what`: responds $($h.Responding), dialog $d, field $([Bar]::Field())" }
function Hidden($file, $more) { Start-Process powershell -WindowStyle Hidden -PassThru -ArgumentList (@('-ExecutionPolicy', 'Bypass', '-File', $file) + $more) }
$d = [Win]::Rect('Select a folder'); if ($d) { [Win]::Click($d[0] + 890, $d[1] + 501); Wait 1.5 }; State 'before'
$r = [Win]::Rect('Assistant')
foreach ($round in 1..3) {
  [Win]::Click($r[0] + 391, $r[1] + 403); Wait 1; [Win]::Keys(0x26); Wait 0.3; [Win]::Keys(0x0D); $icon = Hidden 'look\icon.ps1' 3; Wait 3; State "round $round open"
  $d = [Win]::Rect('Select a folder'); if ($d) { [Win]::Click($d[0] + 890, $d[1] + 501); Wait 1.5 }; State "round $round cancelled"
}
[Win]::Click($r[0] + 600, $r[1] + 403); Wait 0.5; [System.Windows.Forms.SendKeys]::SendWait('Still here'); Wait 1; Shot 19-after 75
