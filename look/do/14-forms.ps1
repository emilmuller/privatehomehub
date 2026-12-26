. .\look\tools.ps1
Page 'mail-settings'; Press 'Add mailbox' 'Settings'; Wait 2
Keys 'bob@bergs.example'; Keys '{ENTER}'; Wait 5; Shot 14-mail-known
Keys '{BACKSPACE}'; Wait 1; Shot 14-mail-typing
Keys '^a'; Keys 'someone@post.example'; Keys '{ENTER}'; Wait 0.4; Shot 14-mail-waits; Wait 8; Shot 14-mail-other; "--- mail"; Says '' 'Settings' | Select-Object -Last 20
Keys '{ESC}'; Wait 1; Names 'after escape' | Select-Object -First 4
Page 'calendar'; [Win]::Click(126, 700); Wait 0.3; [Win]::Wheel(-3000); Wait 1; Press 'Add calendar' 'Calendar'; Wait 2; Shot 14-calendar
