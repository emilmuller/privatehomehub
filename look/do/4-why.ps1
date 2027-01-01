. .\look\tools.ps1
Get-Process homehub*, postgres* | ft Id, ProcessName, StartTime
Get-Content D:\home1b.txt -Tail 12; "--- errors"; Get-Content D:\home1b-errors.txt -Tail 30
"--- memory"; Get-CimInstance Win32_OperatingSystem | fl FreePhysicalMemory, TotalVisibleMemorySize; Get-PSDrive C, D | ft Name, Free
