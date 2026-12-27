. .\look\tools.ps1
# A file of this computer, by the window of Windows that chooses one.
$folder = "$env:USERPROFILE\Documents"; New-Item -ItemType Directory -Force $folder | Out-Null
Set-Content "$folder\Warranty.txt" "Warranty of the boiler, 5 years"
Copy-Item "$env:WINDIR\Web\Wallpaper\Windows\img0.jpg" "$folder\Boiler photo.jpg" -ErrorAction SilentlyContinue
Get-ChildItem $folder | % { $_.Name }
# The PDF stands before the calendar.
[Win]::List() -split "`n" | ? { $_ -match '\] (Boiler manual.*?)(   <- in front)?$' } | % { CloseHub $matches[1] }; Wait 2; Names 'closed'
Says 'ttachment' ''
Press 'Add attachment' ''; Wait 2; Shot 12-menu; Says 'Upload' ''
Press 'Upload files' ''; Wait 5; Shot 12-dialog; Names 'dialog'
Keys "$folder\Warranty.txt"; Keys '{ENTER}'; Wait 1; Shot 12-uploading; Wait 5; Shot 12-uploaded
Says 'Warranty' ''
Log
