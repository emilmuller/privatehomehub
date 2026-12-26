cd "$RUNNER_TEMP"
for try in $(seq 90); do gh run download "$GITHUB_RUN_ID" -R "$GITHUB_REPOSITORY" -n home -D home-program && break; sleep 15; done
ls home-program home-program/postgres
