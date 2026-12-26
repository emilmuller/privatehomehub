. .\look\tools.ps1
Press 'Cancel' 'Add mailbox'; Wait 1
Page 'mail-settings'; Press 'Add mailbox'; Wait 2
Keys 'bob@bergs.example'; Keys '{ENTER}'; Wait 5; Shot 10-mail-known
Keys '{BACKSPACE}'; Wait 1; Shot 10-mail-typing
Keys '^a'; Keys 'someone@post.example'; Keys '{ENTER}'; Wait 0.4; Shot 10-mail-waits; Wait 8; Shot 10-mail-other; "--- mail"; Says '' 'Add mailbox'
Keys '{ESC}'; Wait 1; Names 'after escape'
Page 'calendar'; Press 'Calendar settings'; Wait 2; Shot 10-calendar; "--- calendar"; Says '' 'Calendar' | Select-Object -First 40
