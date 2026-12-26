. .\look\tools.ps1
. .\look\tree.ps1
$t = "$env:RUNNER_TEMP"
Add-Type 'using System; using System.Runtime.InteropServices; public static class Effects { [DllImport("user32.dll", EntryPoint = "SystemParametersInfoW")] static extern bool Set(uint a, uint b, IntPtr c, uint f); public static bool Animate(bool on) { return Set(0x1043, 0, (IntPtr)(on ? 1 : 0), 3); } }'
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force } catch { "$_" }
Wait 6; $p = Get-Process homehub | sort StartTime | select -First 1
Shot 4-a-large 92; [Tree]::Desktop(); Load 5
"still"; Wait 5; Load 6
"animations: $([Effects]::Animate($true))"; Wait 4; Shot 4-b-moves 92; Wait 1; Shot 4-c-moves 92; Load 6
Get-Content "$t\app.txt" -Tail 8 | % { $_.Substring(0, [Math]::Min(230, $_.Length)) }
"--- quit"
Start-Process -FilePath .\target\debug\homehub.exe -ArgumentList '--quit'; Wait 4; Shot 4-d-quit; [Tree]::Desktop()
"left: $((Get-Process homehub -ErrorAction SilentlyContinue | measure).Count)"
