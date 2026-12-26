. .\look\tools.ps1
$app = App; [Win]::Keys(0x5B, 0x4E); Wait 2; Shot 36-center 75; [Win]::Keys(0x1B); Wait 0.5
Get-ChildItem 'HKCU:\Software\Classes\AppUserModelId' | % { "$($_.PSChildName): $($_.GetValue('DisplayName')), $($_.GetValue('CustomActivator'))" }
Get-ChildItem 'HKCU:\Software\Classes\CLSID' -ErrorAction SilentlyContinue | % { "$($_.PSChildName): $((Get-Item "$($_.PSPath)\LocalServer32" -ErrorAction SilentlyContinue).GetValue(''))" }
