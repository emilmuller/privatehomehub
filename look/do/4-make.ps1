. .\look\tools.ps1
New-Item -ItemType Directory -Force D:\skill\weekly-menu\scripts, D:\skill\weekly-menu\references | Out-Null
$enc = New-Object System.Text.UTF8Encoding $false
[IO.File]::WriteAllText("D:\skill\weekly-menu\SKILL.md", @'
---
name: weekly-menu
description: Plans the dinners of a week. Use it when someone asks what to cook, wants a shopping list for the week, or says that nobody knows what's for dinner.
license: MIT
compatibility: Needs Python 3
metadata:
  author: someone
  version: "1.2"
---

# Weekly menu

1. Look at the calendar to see who is at home each evening.
2. Run `scripts/plan.py` with the number of people for each day.
3. Choose dishes from [the list](references/dishes.md). Fish on two days, and nothing twice.

   Ask if somebody has a wish before you go on.
4. Put what is missing on the shopping list.
'@, $enc)
[IO.File]::WriteAllText("D:\skill\weekly-menu\scripts\plan.py", "print('Seven days')`n", $enc)
[IO.File]::WriteAllText("D:\skill\weekly-menu\references\dishes.md", "# Dishes`n`n- Salmon with potatoes`n- Tomato soup`n- Tacos`n", $enc)
Compress-Archive -Force -Path D:\skill\weekly-menu -DestinationPath D:\skill\weekly-menu.zip
Get-Item D:\skill\weekly-menu.zip
