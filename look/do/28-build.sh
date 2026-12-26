# The test home still runs, so only the app is built again.
cargo build --locked -p hub-desktop -p hub-test-home --bin homehub > "$RUNNER_TEMP/build.log" 2>&1; echo "built: $?"; tail -c 1500 "$RUNNER_TEMP/build.log"
