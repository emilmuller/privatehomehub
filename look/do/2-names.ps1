. .\look\tools.ps1
# The same pretend models with the names of real ones, so that the ranking looks like at home.
taskkill /F /IM homehub.exe; taskkill /F /IM homehub-test-home.exe; taskkill /F /IM postgres.exe; Wait 4
Get-ChildItem D:\home1 -Recurse -Filter ai.json -ErrorAction SilentlyContinue | % {
  $was = [IO.File]::ReadAllText($_.FullName)
  if ($was -match '127\.0\.0\.1:(\d+)') { $port = $matches[1]; "$($_.FullName) $port"
    [IO.File]::WriteAllText($_.FullName, [IO.File]::ReadAllText("$PWD\look\ai.json").Replace('47640', $port)) }
}
$env:HOMEHUB_SIGN_IN = 'bob:123'; $env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'
Start-Process -WindowStyle Hidden -FilePath .\target\debug\homehub-test-home.exe -ArgumentList '--friends','--pretend-weather','--data','D:\home1','--no-photo-search','--no-photo-reading' -RedirectStandardOutput D:\home1b.txt -RedirectStandardError D:\home1b-errors.txt
Wait 25
Get-Content D:\home1b.txt -Tail 4
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app1b.txt -RedirectStandardError D:\app1b-errors.txt
Wait 3; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 20; Shot 2-start; Names "started"
Get-Content D:\app1b.txt -Tail 5; Get-Content D:\app1b-errors.txt -Tail 5
