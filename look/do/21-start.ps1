. .\look\tools.ps1
$env:RUST_MIN_STACK = '8388608'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--pretend-weather','--friends','--data',"$env:RUNNER_TEMP\home2",'--no-photo-search','--no-photo-reading','--no-transcription','--no-search-model' -RedirectStandardOutput "$env:RUNNER_TEMP\home2.txt" -RedirectStandardError "$env:RUNNER_TEMP\home2-errors.txt"
for ($i = 0; $i -lt 110; $i++) { Wait 2; if ("$(Get-Content "$env:RUNNER_TEMP\home2.txt" -Raw -ErrorAction SilentlyContinue) $(Get-Content "$env:RUNNER_TEMP\home2-errors.txt" -Raw -ErrorAction SilentlyContinue)" -match 'is ready on') { break } }
"after $($i * 2) seconds"; Wait 4
Get-Content "$env:RUNNER_TEMP\home2.txt" -Tail 25
"--- errors"; Get-Content "$env:RUNNER_TEMP\home2-errors.txt" -Tail 10
