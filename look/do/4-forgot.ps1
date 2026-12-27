. .\look\tools.ps1
Get-Process homehub -ErrorAction SilentlyContinue | Stop-Process -Force; Wait 2
Remove-Item Env:HOMEHUB_SIGN_IN
$env:HOMEHUB_APP_DATA = "$env:RUNNER_TEMP\app2"; $env:RUST_LOG = 'info'; $env:RUST_MIN_STACK = '8388608'
Start-Process -WindowStyle Hidden -FilePath .\programs\homehub.exe -RedirectStandardOutput "$env:RUNNER_TEMP\app.txt" -RedirectStandardError "$env:RUNNER_TEMP\app-errors.txt"
Wait 15; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 2; Shot 4-start; Texts
Type '127.0.0.1:7444{ENTER}'; Wait 5; Shot 4-sign-in; "--- sign in"; Texts
Type 'bob'; Press 'Forgot your password?'; Wait 2; Shot 4-forgot; "--- forgot"; Texts
Press "I don't have a recovery code"; Wait 2; Shot 4-help; "--- help"; Texts
[System.Windows.Forms.Clipboard]::SetText((Get-Content "$env:RUNNER_TEMP\code.txt" -Raw).Trim())
$p = [Hub]::At('Recovery code', ''); if ($p) { [Win]::Click($p[0], $p[1]) }; Type '^v'; Wait 1; Shot 4-typed
Type '{ENTER}'; Wait 5; Shot 4-password; "--- new password"; Texts
Type 'a new password for bob{ENTER}'; Wait 8; Shot 4-next; "--- next"; Texts
Press 'Not now'; Wait 4; Shot 4-code; "--- code"; Texts
Press 'Create recovery code'; Wait 4; Shot 4-new-code; "--- new code"; Texts
Press "I've saved it"; Wait 8; Shot 4-inside; "--- inside"; Texts
Log 15
