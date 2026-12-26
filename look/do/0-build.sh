cargo build --locked --message-format short -p hub-desktop > build.log 2>&1; result=$?
grep -E "error|warning" build.log | head -40; tail -n 3 build.log; echo "result $result"
