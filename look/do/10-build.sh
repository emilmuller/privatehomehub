# The build before was cut off, but may still go on.
taskkill //F //IM cargo.exe; taskkill //F //IM rustc.exe; sleep 2
cargo build --locked -p hub-desktop -p hub-test-home --bin homehub > "$RUNNER_TEMP/build.log" 2>&1; echo "built: $?"; tail -c 1500 "$RUNNER_TEMP/build.log"
