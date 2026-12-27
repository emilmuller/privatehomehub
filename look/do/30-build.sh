# With what came since the machine began.
. look/say.sh; newest; git log --oneline -1
cargo build --locked -p hub-desktop -p hub-test-home > "$RUNNER_TEMP/build.log" 2>&1; result=$?
tail -c 3000 "$RUNNER_TEMP/build.log"; exit $result
