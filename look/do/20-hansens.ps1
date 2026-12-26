. .\look\tools.ps1
Press 'The Hansens' 'People'; Wait 4; Shot 20-hansens
[Win]::Move(1480, 600); 1..30 | % { [Win]::Wheel(-120); Wait 0.05 }; Wait 2; Shot 20-hansens-below
"--- what it says"; Says '' 'People'; Says '' 'Hansen'
