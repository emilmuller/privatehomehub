. .\look\tools.ps1
$app = App; Shot 47-started 60
# Starts it twice more. What it has told already must not come again.
1..2 | % { Stop-Process -Id (Hub).Id -Force; Wait 1; Open '--quiet'; Wait 8; Shot "47-quiet-$_" 60 }
Open '--open messages'; Wait 4; $r = [Win]::Rect('Messages'); [Win]::Click($r[0] + 390, $r[1] + 26); Wait 2; Shot 47-info 75; Strip 47-taskbar; Bar; Names 'with a small window'
[Win]::Hold(0x12); [Win]::Keys(0x09); Wait 1; Shot 47-alt-tab 70; [Win]::Let(0x12); Wait 0.5; CloseHub
