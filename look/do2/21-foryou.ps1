. .\look\tools.ps1
Remove-Item -Recurse -Force D:\appdata -ErrorAction SilentlyContinue
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_APP_DATA = 'D:\appdata'; $env:RUST_LOG = 'info'; $env:HUB_GLASS = '1'
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 14; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Shot 21-a-start; Names "start"
$r = [Win]::Rect("For you"); "for you $r"
if ($r) {
  $x = $r[0] + 120; $y = $r[1] + 90
  [Win]::Move($x, $y); Wait 0.8; Shot 21-b-hover
  [Win]::Wheel(-120); Wait 0.15; Shot 21-c-turning; Wait 0.8; Shot 21-d-second
  [Win]::Wheel(-120); Wait 1; Shot 21-e-third
  [Win]::Wheel(120); Wait 1; Shot 21-f-second-again
  [Win]::Right($x, $y); Wait 1; Shot 21-g-menu; Names "menu"; [Win]::Keys(27); Wait 0.6
  [Win]::Down($x, $y); [Win]::Glide($x, $y, $x - 500, $y + 200, 20); Wait 0.2; Shot 21-h-dragged; [Win]::Up(); Wait 1; Shot 21-i-dropped; Names "dropped"
}
Get-Content D:\app-.txt -Tail 6
