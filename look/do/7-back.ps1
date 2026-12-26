. .\look\tools.ps1
$env:RUST_MIN_STACK = '8388608'
Page 'calendar'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--pretend-weather','--friends','--data',"$env:RUNNER_TEMP\home",'--no-photo-search','--no-photo-reading','--no-transcription','--no-search-model' -RedirectStandardOutput "$env:RUNNER_TEMP\home.txt" -RedirectStandardError "$env:RUNNER_TEMP\home-errors.txt"
for ($i = 0; $i -lt 60; $i++) { Wait 2; if ((Get-Content "$env:RUNNER_TEMP\home.txt" -Raw -ErrorAction SilentlyContinue) -match 'is ready') { break } }
"after $($i * 2) seconds"; Wait 15; Shot 7-back-calendar
Page 'mail'; Shot 7-back-mail
Page 'photos'; Shot 7-back-photos
Log 25
