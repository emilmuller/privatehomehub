# What the scripts here share. Results are written outside of the checkout and copied to a second one, because programs that
# still run hold their files open, and git can't work around those.
branch=claude/project-thread-tj5s7k
export LOOK_OUT="$RUNNER_TEMP/out"
results="$RUNNER_TEMP/results"
mkdir -p "$LOOK_OUT"
[ -d "$results" ] || git worktree add -q --detach "$results" HEAD
send() { # puts what is new on the branch
  mkdir -p "$results/look/out"
  cp -r "$LOOK_OUT/." "$results/look/out/" 2> /dev/null
  ( cd "$results" && git add -A look/out && { git diff --cached --quiet || git commit -qm "Look: $1"; }
    for try in 1 2 3 4 5; do
      timeout -k 5 60 git pull -q --rebase origin "$branch" && timeout -k 5 60 git push -q origin HEAD:"$branch" && break
      git rebase --abort 2> /dev/null; sleep 2
    done )
}
say() { echo "$(date -u +%H:%M:%S) $1" | tee -a "$LOOK_OUT/log.txt"; send "$1"; }
newest() { # takes in scripts and code that came since, but nothing of what was found
  timeout -k 5 60 git fetch -q origin "$branch"
  [ -z "$(git diff --name-only HEAD FETCH_HEAD -- . ':!look/out')" ] || git checkout -q -f --detach FETCH_HEAD
}
