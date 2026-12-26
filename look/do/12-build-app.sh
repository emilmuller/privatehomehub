cargo build --locked --message-format short -p hub-desktop -p hub-test-home > build.log 2>&1; result=$?
grep -E "error|warning" build.log | head -60; tail -n 5 build.log; echo "result $result"
