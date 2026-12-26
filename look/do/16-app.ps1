# In a process of its own, so that what it did is here even if it hangs.
$o = "look\$($env:LOOK_OUT.Replace('/', '\'))"
$p = Start-Process powershell -PassThru -WindowStyle Hidden -ArgumentList '-ExecutionPolicy','Bypass','-File','look\parts\app.ps1' -RedirectStandardOutput "$env:RUNNER_TEMP\app-look.txt" -RedirectStandardError "$env:RUNNER_TEMP\app-look-errors.txt"
if (!$p.WaitForExit(260000)) { "it hangs"; $p.Kill() }
Get-Content "$env:RUNNER_TEMP\app-look.txt"; Get-Content "$env:RUNNER_TEMP\app-look-errors.txt" -TotalCount 30
