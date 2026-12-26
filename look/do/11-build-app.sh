export GITHUB_ENV="$RUNNER_TEMP/postgres-env"
bash .github/get-postgres.sh; cat "$GITHUB_ENV"
cargo build --locked --message-format short -p hub-desktop > build.log 2>&1; result=$?
grep -E "error|warning" build.log | head -60; tail -n 5 build.log; echo "result $result"
