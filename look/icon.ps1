# Shows an icon beside the clock for so many seconds.
param($seconds)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$icon = New-Object System.Windows.Forms.NotifyIcon; $icon.Icon = [System.Drawing.SystemIcons]::Information; $icon.Text = 'An icon'; $icon.Visible = $true
$until = (Get-Date).AddSeconds($seconds); while ((Get-Date) -lt $until) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 50 }
$icon.Visible = $false; $icon.Dispose()
