. .\look\tools.ps1
$app = App; Open '--open messages'; Wait 4; $r = [Win]::Rect('Messages'); "window: $r"
[Win]::Click($r[0] + 667, $r[1] + 26); Wait 1.5; Shot 42-assistant 70; Names 'after a click on Assistant'
