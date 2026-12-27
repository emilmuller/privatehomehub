. .\look\tools.ps1
[Win]::Click(688, 229); Wait 3; [System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 4; Shot 12-saved
Get-ChildItem $env:USERPROFILE\Downloads | % { $_.Name }
[Win]::Click(100, 967); Wait 3; Shot 12-instructions
