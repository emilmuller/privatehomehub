. .\look\tools.ps1
# This build gives the second home the port of the notebook, so the apps get other ones.
$env:RUST_MIN_STACK = '8388608'
Get-Process homehub -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--pretend-weather','--friends','--fork','--apps-listen','127.0.0.1:7490','--data',"$env:RUNNER_TEMP\home",'--no-photo-search','--no-photo-reading','--no-transcription','--no-search-model' -RedirectStandardOutput "$env:RUNNER_TEMP\home.txt" -RedirectStandardError "$env:RUNNER_TEMP\home-errors.txt"
for ($i = 0; $i -lt 100; $i++) { Wait 2; if ((Get-Content "$env:RUNNER_TEMP\home.txt" -Raw -ErrorAction SilentlyContinue) -match 'is ready') { break }; if (!(Get-Process homehub-test-home -ErrorAction SilentlyContinue)) { "it stopped"; break } }
"after $($i * 2) seconds"; Wait 3
Get-Content "$env:RUNNER_TEMP\home.txt" -Tail 25
"--- errors"; Get-Content "$env:RUNNER_TEMP\home-errors.txt" | ? { $_ -notmatch 'Asked a model|segment' } | Select-Object -Last 15
