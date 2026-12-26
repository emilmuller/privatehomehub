#!/bin/bash
# Builds, then does one script of look/do2 after the other as they come, until one of them is called "stop".
branch=claude/project-thread-7xvl4s
git config user.name "github-actions[bot]"; git config user.email "41898282+github-actions[bot]@users.noreply.github.com"
git checkout -q -B look-here
export LOOK_OUT=out2
mkdir -p look/out2
say() { # what happened, and everything new in look/out2
  echo "$(date -u +%H:%M:%S) $1" | tee -a look/out2/log.txt
  git add -A look/out2; git commit -qm "Look: $1"
  for try in 1 2 3 4 5; do
    git pull -q --rebase origin "$branch" && git push -q origin HEAD:"$branch" && return
    sleep 2
  done
}
build() {
  cargo build --locked -p "$1" > build.log 2>&1; result=$?
  tail -c 6000 build.log > "look/out2/build-$1.txt"
  say "built $1: $result"
}
say "began on $(powershell -c '[Environment]::OSVersion.Version.ToString()')"
powershell -ExecutionPolicy Bypass -File look/first.ps1 > look/out2/first.txt 2>&1
say "the desktop"
export CARGO_INCREMENTAL=1
build hub-desktop
build hub-test-home
touch /tmp/done
while :; do
  git pull -q --rebase origin "$branch"
  for script in $(ls look/do2 2>/dev/null | sort -n); do
    grep -qx "$script" /tmp/done && continue
    echo "$script" >> /tmp/done
    case "$script" in
      *stop*) say "stopped"; exit 0 ;;
      *.sh) timeout 1500 bash "look/do2/$script" > "look/out2/$script.txt" 2>&1 ;;
      *.ps1) timeout 300 powershell -ExecutionPolicy Bypass -File "look/do2/$script" > "look/out2/$script.txt" 2>&1 ;;
    esac
    say "did $script: $?"
  done
  sleep 4
done
