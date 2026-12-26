$p = Start-Process powershell -PassThru -WindowStyle Hidden -ArgumentList '-ExecutionPolicy','Bypass','-File','look\parts\large.ps1' -RedirectStandardOutput "$env:RUNNER_TEMP\look4.txt" -RedirectStandardError "$env:RUNNER_TEMP\look4-errors.txt"
if (!$p.WaitForExit(200000)) { "it hangs"; $p.Kill() }
Get-Content "$env:RUNNER_TEMP\look4.txt"; Get-Content "$env:RUNNER_TEMP\look4-errors.txt" -TotalCount 30
