. .\look\tools.ps1
# The machine leaves a notification up until someone closes it, so close it first.
[Win]::Click(1876, 896); Wait 2; $app = App; Wait 8; Shot 54-started 60
Stop-Process -Id (Hub).Id -Force; Wait 1; Open '--quiet'; Wait 10; Shot 54-again 60
@'
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
foreach ($id in Get-ChildItem HKCU:\Software\Classes\AppUserModelId | % PSChildName | ? { $_ -like 'PrivateHomeHub*' }) {
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.GetHistory($id) | % { '{0} tag={1} {2}' -f $id, $_.Tag, $_.Content.InnerText } } catch { $id + ' none' }
}
'@ | Set-Content $env:TEMP\list.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File $env:TEMP\list.ps1
