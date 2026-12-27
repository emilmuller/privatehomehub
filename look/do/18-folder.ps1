. .\look\tools.ps1
$app = App
function State($what) { $h = Hub; "$what`: responds $($h.Responding), field $([Bar]::Field())" }
Open '--open assistant'; Wait 5; $r = [Win]::Rect('Assistant'); "assistant at $r"
[Win]::Click($r[0] + 391, $r[1] + 403); Wait 1.5; Shot 18-plus 75
[Win]::Keys(0x28); Wait 0.3; [Win]::Keys(0x0D); Wait 4; State 'after the first entry'; Shot 18-first 75; Names 'after the first entry'
[Win]::Keys(0x1B); Wait 1.5; State 'closed again'
[Win]::Click($r[0] + 391, $r[1] + 403); Wait 1.5; [Win]::Keys(0x26); Wait 0.3; [Win]::Keys(0x0D); Wait 4; State 'after the last entry'; Shot 18-last 75; Names 'after the last entry'
