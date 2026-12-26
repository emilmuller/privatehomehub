. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_MARK = 'off'
Start-Process .\target\debug\homehub.exe -ArgumentList "--install"
Wait 12
Names "installed"; Shot 2-installed; Bar
Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Recurse -Filter *.lnk | % { $_.FullName.Substring($env:APPDATA.Length) }
Get-Process homehub | Format-Table Id, Path
