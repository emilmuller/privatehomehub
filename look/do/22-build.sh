# What came in since the machine began.
cargo build --locked -p hub-desktop -p hub-test-home > "$RUNNER_TEMP/build.log" 2>&1; echo "built: $?"; tail -c 3000 "$RUNNER_TEMP/build.log"
