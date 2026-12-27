. .\look\tools.ps1
function Keys($words) { [System.Windows.Forms.SendKeys]::SendWait($words); Wait 0.5 }
Press 'Set up' 'Settings'; Wait 2.5; Shot 6-dialog
Says '' 'Web address' | Select-Object -First 20
$p = [Hub]::At('Own domain', ''); if ($p) { [Win]::Click($p[0], $p[1]); Wait 1 }
Press 'Address'; Wait 0.5; Keys 'home.example.com'; Shot 6-typed; Keys '{ENTER}'; Wait 5; Shot 6-after
Says '' 'Settings' | ? { $_ -notmatch 'ListItem|Visible' } | Select-Object -First 50
