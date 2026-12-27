export CARGO_INCREMENTAL=1
taskkill //F //IM homehub.exe; taskkill //F //IM homehub-test-home.exe; taskkill //F //IM postgres.exe
git log -1 --format='%h %s'
cargo build --locked --bin homehub --bin homehub-test-home > build.log 2>&1; echo "ended with $?"; grep -E "^(error|warning: unused)" -A9 build.log | head -80; tail -3 build.log
