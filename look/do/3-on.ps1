$p = Start-Process powershell -PassThru -WindowStyle Hidden -ArgumentList '-ExecutionPolicy','Bypass','-File','look\parts\on.ps1' -RedirectStandardOutput "$env:RUNNER_TEMP\look.txt" -RedirectStandardError "$env:RUNNER_TEMP\look-errors.txt"
if (!$p.WaitForExit(200000)) { "it hangs"; $p.Kill() }
Get-Content "$env:RUNNER_TEMP\look.txt"; Get-Content "$env:RUNNER_TEMP\look-errors.txt" -TotalCount 30
