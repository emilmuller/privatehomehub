. .\look\tools.ps1
App 'app2'; Shot 4-start
Reach '127.0.0.1:7444'; Shows 'Forgot your password?' 30; Wait 1; Shot 4-sign-in
Keys 'bob'; PressLike 'Forgot your password?'; Shows "I don't have a recovery code"; Shot 4-forgot
PressLike "I don't have a recovery code"; Wait 2; Shot 4-help
# A wrong code opens nothing.
$p = [Hub]::At('Recovery code', ''); if ($p) { [Win]::Click($p[0], $p[1]) } else { Fail 'no field for the code' }
Keys 'AAAA-AAAA-AAAA-AAAA-AAAA-AAAA{ENTER}'; Wait 4; Shows 'Recovery code'; Lacks 'Sign out my other devices' 1; Shot 4-wrong
[System.Windows.Forms.Clipboard]::SetText((Get-Content "$env:RUNNER_TEMP\code.txt" -Raw).Trim())
$p = [Hub]::At('Recovery code', ''); if ($p) { [Win]::Click($p[0], $p[1]) }; Keys '^a'; Keys '^v'; Shot 4-typed
Keys '{ENTER}'; Shows 'Sign out my other devices'; Shot 4-password
Keys 'a new password for bob{ENTER}'; Shows 'Not now' 40; Wait 1; Shot 4-next; "--- next"; Texts
# Windows can keep a passkey, so it offers that first.
if (!([Hub]::At('Create recovery code', ''))) { Shows 'Create passkey'; PressLike 'Not now' }
PressLike 'Create recovery code'; Shows "I've saved it"; Shows 'Print'; Shot 4-new-code
PressLike "I've saved it"; Wait 6; if ([Hub]::At('Not now', '')) { Press 'Not now'; Wait 4 }
Shows 'Search, add or ask' 30; Shot 4-inside
# The code from before was for once.
App 'app3'; Reach '127.0.0.1:7444'; Shows 'Forgot your password?' 30; Wait 1; Keys 'bob'; PressLike 'Forgot your password?'; Shows "I don't have a recovery code"
$p = [Hub]::At('Recovery code', ''); if ($p) { [Win]::Click($p[0], $p[1]) }; Keys '^a'; Keys '^v'; Keys '{ENTER}'; Wait 4; Lacks 'Sign out my other devices' 1; Shot 4-used
Log 15
