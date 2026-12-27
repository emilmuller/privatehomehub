. .\look\tools.ps1
ClickButton 'Christmas 2026'; ClickButton 'Microsoft Edge'; ClickButton 'Edge'
[Bar]::Buttons() | % { "$_" }
Wait 2; Shot 9-album
[Win]::Click(1700, 780); Wait 4; Shot 9-photo
[System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Wait 1
[System.Windows.Forms.SendKeys]::SendWait('^{END}'); Wait 3; Shot 9-end
