. .\look\tools.ps1
$env:HOMEHUB_APP_DATA = "$env:RUNNER_TEMP\alice"; $env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_PRETEND_CALLS = '1'; $env:RUST_LOG = 'info'; $env:RUST_MIN_STACK = '8388608'
$bobs = (Get-Process homehub).Id
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub.exe -ArgumentList '--open messages' -RedirectStandardOutput "$env:RUNNER_TEMP\alice.txt" -RedirectStandardError "$env:RUNNER_TEMP\alice-errors.txt"
Wait 20; Shot 13-alice; Names 'alice'; "bob is $bobs"
"--- names"; Says 'erg' 'Messages'
Get-Content "$env:RUNNER_TEMP\alice.txt" -Tail 8
