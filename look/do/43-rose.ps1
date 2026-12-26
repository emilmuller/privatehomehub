. .\look\tools.ps1
$app = App; $r = [Win]::Rect('Contact info'); if (!$r) { [Win]::Click(1591, 34); Wait 1.5; $r = [Win]::Rect('Contact info') }; "info: $r"
[Win]::Click($r[0] + 110, $r[1] + 268); Wait 1.5; Shot 43-without 70
CloseHub 'Contact info'; Wait 1; $r = [Win]::Rect('Messages'); [Win]::Click($r[0] + 600, $r[1] + 684); Wait 0.5
[System.Windows.Forms.SendKeys]::SendWait('We have cake{ENTER}'); Wait 0.4; Shot 43-said 60; CloseHub
1..5 | % { Wait 1.2; Shot "43-banner-$_" 70 }
