. .\look\tools.ps1
$env:HOMEHUB_SIGN_IN = "bob:123"; $env:HOMEHUB_APP_DATA = "D:\appdata"; $env:RUST_LOG = "info"; $env:HUB_GLASS = "1"
Start-Process -FilePath .\target\debug\homehub.exe -RedirectStandardOutput D:\app-.txt -RedirectStandardError D:\app--errors.txt
Wait 3; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 22; Shot 2-start; Names "started"
[System.Windows.Forms.SendKeys]::SendWait("connectors"); Wait 3; Shot 2-search
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 5; Shot 2-connectors; Names "connectors"
