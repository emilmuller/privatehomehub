. .\look\tools.ps1
$told = "$env:LOCALAPPDATA\PrivateHomeHub"
"--- what it has told"; Get-ChildItem $told -Recurse -Filter *.json | ? FullName -match 'told' | % { "$($_.FullName.Substring($told.Length)) $($_.LastWriteTime.ToString('HH:mm:ss')) $(Get-Content $_ -Raw)" }
$list = { [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null }
# Windows PowerShell can read the list, the newer one can't.
$read = @'
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
foreach ($id in Get-ChildItem HKCU:\Software\Classes\AppUserModelId | % PSChildName | ? { $_ -like 'PrivateHomeHub*' }) {
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.GetHistory($id) | % { "$id tag=$($_.Tag) group=$($_.Group) until=$($_.ExpirationTime) $($_.Content.InnerText)" } } catch { "${id}: $_" }
}
'@
function Told-Now { powershell -NoProfile -Command $read }
"--- before"; Told-Now
Shot 53-before 60
Get-Process ShellExperienceHost -ErrorAction SilentlyContinue | % { "$($_.Id) since $($_.StartTime)" }
Stop-Process -Id (Hub).Id -Force; Wait 12; Shot 53-off 60
Open '--quiet'; Wait 4; Shot 53-on 60; Wait 10; Shot 53-later 60
"--- after"; Told-Now
