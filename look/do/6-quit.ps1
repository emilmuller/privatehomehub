$p = Start-Process powershell -PassThru -WindowStyle Hidden -ArgumentList '-ExecutionPolicy','Bypass','-File','look\parts\quit.ps1' -RedirectStandardOutput "$env:RUNNER_TEMP\look6.txt" -RedirectStandardError "$env:RUNNER_TEMP\look6-errors.txt"
if (!$p.WaitForExit(200000)) { "it hangs"; $p.Kill() }
Get-Content "$env:RUNNER_TEMP\look6.txt"; Get-Content "$env:RUNNER_TEMP\look6-errors.txt" -TotalCount 30
