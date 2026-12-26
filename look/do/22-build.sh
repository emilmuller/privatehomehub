# The app with what changed since.
taskkill //IM homehub.exe //F
cargo build --locked -p hub-desktop > "$RUNNER_TEMP/build-2.log" 2>&1; result=$?
tail -c 3000 "$RUNNER_TEMP/build-2.log"; echo "exit $result"
