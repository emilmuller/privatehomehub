. .\look\tools.ps1
$app = App
function Say($what) { "$([DateTime]::UtcNow.ToString('HH:mm:ss.fff')) $what" }
function Hidden($file, $more) { Start-Process powershell -WindowStyle Hidden -PassThru -ArgumentList (@('-ExecutionPolicy', 'Bypass', '-File', $file) + $more) }
# An icon that Windows knows can be moved out of the list behind the arrow.
$icon = Hidden 'look\icon.ps1' 4; Wait 3
Get-ChildItem 'HKCU:\Control Panel\NotifyIconSettings' -ErrorAction SilentlyContinue | % { $p = Get-ItemProperty $_.PSPath; "$($p.ExecutablePath) $($p.IsPromoted)"; if ($p.ExecutablePath -like '*powershell*') { Set-ItemProperty $_.PSPath IsPromoted 1 -Type DWord } }
Wait 6; Strip 3-before; 'field and buttons'; Bar
$ears = Hidden 'look\events.ps1' 60, "$out\3-heard.txt"; Wait 4
Say 'an icon for 6 s'; $icon = Hidden 'look\icon.ps1' 6; Wait 5; Strip 3-icon; Say 'the icon should be there'; Wait 6
Say 'the icon should be gone'; Strip 3-icon-gone
Say 'open Photos'; Open '--open photos'; Wait 4
Say 'notepad'; Start-Process notepad; Wait 4
Say 'something without a program'; Set-Content "$env:TEMP\a.odd" 'a'; Start-Process explorer "$env:TEMP\a.odd"; Wait 5
Say 'charmap'; Start-Process charmap; Wait 3; Strip 3-odd
Say 'closes them'; Get-Process OpenWith, charmap, notepad -ErrorAction SilentlyContinue | Stop-Process; Wait 3
Say 'closes Photos'; CloseHub; Wait 3
$ears.WaitForExit(40000) | Out-Null; Get-Content "$out\3-heard.txt" | Measure-Object -Line
