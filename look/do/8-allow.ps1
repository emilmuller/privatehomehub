. .\look\tools.ps1
Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force; Wait 2
New-Item -Path HKLM:\SOFTWARE\Policies\Microsoft\Edge -Force | Out-Null
Set-ItemProperty -Path HKLM:\SOFTWARE\Policies\Microsoft\Edge -Name HideFirstRunExperience -Value 1 -Type DWord
Shot 8-dialog
[Win]::Click(340, 489); Wait 9; Shot 8-page
[System.Windows.Forms.SendKeys]::SendWait("{TAB}{ENTER}"); Wait 3; Shot 8-allowed; Names "allowed"
Wait 5; Shot 8-later; Names "later"
