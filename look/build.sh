#!/bin/bash
# Builds the app and the test home. Cargo goes by the dates of files, and a fresh checkout has only new ones, so everything
# gets an old date except what changed since the build that was kept.
git config user.name "github-actions[bot]"; git config user.email "41898282+github-actions[bot]@users.noreply.github.com"
. look/say.sh
say "began on $(powershell -c '[Environment]::OSVersion.Version.ToString()')"
git ls-files -z | xargs -0 touch -c -d 2020-01-01
if [ -f target/look-commit ]; then
  kept=$(cat target/look-commit)
  git fetch -q --depth 1 origin "$kept" && git diff --name-only -z "$kept" HEAD | xargs -0 -r touch -c
  say "goes on from $kept, $(git diff --name-only "$kept" HEAD | wc -l) files changed"
fi
newest
while :; do
  cargo build --locked -p hub-desktop -p hub-test-home > "$RUNNER_TEMP/build.log" 2>&1; result=$?
  tail -c 6000 "$RUNNER_TEMP/build.log" > "$LOOK_OUT/build.txt"
  git rev-parse HEAD > target/look-commit
  say "built $(git rev-parse --short HEAD): $result"
  [ $result = 0 ] && exit 0
  # Waits for a repair.
  while [ "$(git rev-parse HEAD)" = "$(cat target/look-commit)" ]; do sleep 10; newest; done
done
