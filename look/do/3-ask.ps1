. .\look\tools.ps1
Get-Process homehub -ErrorAction SilentlyContinue | Stop-Process; Wait 2
$env:HOMEHUB_SIGN_IN = "bob:123"; $env:HOMEHUB_APP_DATA = "D:\appdata"; $env:RUST_LOG = "info"; $env:HUB_GLASS = "1"
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 3; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 15
[System.Windows.Forms.SendKeys]::SendWait("what is in my private notebook?"); Wait 2
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 8; Shot 3-asked; Names "asked"; "front $([Win]::Front())"
