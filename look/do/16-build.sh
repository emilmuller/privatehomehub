powershell -c "Stop-Process -Name homehub -Force"
cargo build --locked --bin homehub 2>&1 | tail -4
