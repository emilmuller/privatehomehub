. .\look\tools.ps1
Press 'Christmas 2026' 'Photos'; Wait 3; Shot 5-album
Press 'Share' 'Photos'; Wait 2.5; Shot 5-share
Press 'Set up' 'Photos'; Wait 2.5; Shot 5-address
Press 'Address' 'Photos'; Wait 0.5; Type 'home.example.com'; Shot 5-typed
Says '' 'Photos' | ? { $_ -notmatch 'ListItem|Visible' } | Select-Object -First 60
"--- ports"; Get-NetTCPConnection -State Listen | ? { (Get-Process -Id $_.OwningProcess).ProcessName -like 'homehub*' } | % { "$($_.LocalAddress):$($_.LocalPort)" }
