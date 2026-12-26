export CARGO_INCREMENTAL=1
taskkill //F //IM homehub.exe; taskkill //F //IM homehub-test-home.exe
cargo build --locked -p hub-desktop > build.log 2>&1; echo "desktop $?"; grep -E "^error" -A9 build.log | head -60; tail -3 build.log
cargo build --locked -p hub-test-home > build.log 2>&1; echo "home $?"; grep -E "^error" -A9 build.log | head -60; tail -3 build.log
ls -la target/debug/*.exe; df -h .
