# The next version: build it, let the home restart with it, and install it over the one that runs, as an update does.
powershell -c "Get-Process homehub-test-home | Stop-Process" ; sleep 2
cargo build --locked -p hub-desktop -p hub-test-home > build.log 2>&1; echo "built: $?"; tail -c 1500 build.log
powershell -ExecutionPolicy Bypass -c ". .\\look\\tools.ps1; Start-Process -WindowStyle Hidden -FilePath .\\target\\debug\\homehub-test-home.exe -ArgumentList '--pretend-weather','--data','D:\\home','--no-photo-search','--no-photo-reading' -RedirectStandardOutput look\\out\\home2.txt -RedirectStandardError look\\out\\home2-errors.txt; Wait 15; .\\target\\debug\\homehub.exe --install; Wait 10; Names 'updated'; Strip 7-updated; Bar; Get-Process homehub | Format-Table Id, Path, StartTime"
