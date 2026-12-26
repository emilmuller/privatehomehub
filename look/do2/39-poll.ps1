. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info,homehub=debug,hub_app=debug'; $env:HUB_GLASS = '1'
Get-Process homehub | Stop-Process; Wait 1
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
$began = Get-Date; $last = ""
while (((Get-Date) - $began).TotalSeconds -lt 14) {
  $l = [Win]::List() -split "`n" | ? { $_ -match "GpuiFast::Window" -and $_ -notmatch "362x172" } | % { if ($_ -match '^\s*(\S+)\s+(\d+) (\S+) at (\S+) .*\[(.*?)\] (.*)$') { "$($matches[1]) $($matches[3]) $($matches[6])" } }
  $now = $l -join " | "
  if ($now -ne $last) { "$([int]((Get-Date) - $began).TotalMilliseconds) $now"; $last = $now }
  Start-Sleep -Milliseconds 40
}
Shot 39-end
Get-Content D:\app-.txt -Tail 30
