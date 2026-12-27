taskkill //F //IM homehub.exe; taskkill //F //IM homehub-test-home.exe; taskkill //F //IM postgres.exe; sleep 2
rm -rf "$RUNNER_TEMP/home" "$RUNNER_TEMP/app"
git log --oneline -1
cargo build --locked -p hub-desktop -p hub-test-home > "$RUNNER_TEMP/build.log" 2>&1; result=$?
tail -c 3000 "$RUNNER_TEMP/build.log"; exit $result
