. .\look\tools.ps1
[Win]::Click(688, 229); Wait 4; Shot 11-save
[System.Windows.Forms.SendKeys]::SendWait("D:\skill\back.zip"); Wait 1
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 4; Shot 11-done
Expand-Archive -Force D:\skill\back.zip D:\skill\back
Get-ChildItem -Recurse -File D:\skill\back | % { "$($_.FullName) $($_.Length)" }
Get-Content D:\skill\back\weekly-menu\SKILL.md
"--- different:"
foreach ($f in 'SKILL.md','scripts\plan.py','references\dishes.md') { "$f " + ((Get-FileHash "D:\skill\weekly-menu\$f").Hash -eq (Get-FileHash "D:\skill\back\weekly-menu\$f").Hash) }
