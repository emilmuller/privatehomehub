. .\look\tools.ps1
# Two homes that are connected, and the second one has a hub of its own.
$env:RUST_MIN_STACK = '8388608'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--pretend-weather','--friends','--fork','--data',"$env:RUNNER_TEMP\home",'--no-photo-search','--no-photo-reading','--no-transcription','--no-search-model' -RedirectStandardOutput "$env:RUNNER_TEMP\home.txt" -RedirectStandardError "$env:RUNNER_TEMP\home-errors.txt"
for ($i = 0; $i -lt 130; $i++) { Wait 2; if ((Get-Content "$env:RUNNER_TEMP\home.txt" -Raw -ErrorAction SilentlyContinue) -match 'is ready') { break } }
"after $($i * 2) seconds"; Wait 10
Get-Content "$env:RUNNER_TEMP\home.txt" -Tail 25
"--- errors"; Get-Content "$env:RUNNER_TEMP\home-errors.txt" -Tail 10
