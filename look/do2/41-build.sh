taskkill //IM homehub.exe //F
cargo build --locked -p hub-desktop > build.log 2>&1; result=$?
tail -c 3000 build.log; echo "result $result"
