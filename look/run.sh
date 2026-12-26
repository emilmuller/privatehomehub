#!/bin/bash
# Builds, then does one script of look/do after the other as they come, until one of them is called "stop".
branch=claude/project-thread-flx6vv
git config user.name "github-actions[bot]"; git config user.email "41898282+github-actions[bot]@users.noreply.github.com"
git checkout -q -B look-here
export LOOK_OUT=out
mkdir -p look/out
say() { # what happened, and everything new in look/out
  echo "$(date -u +%H:%M:%S) $1" | tee -a look/out/log.txt
  # One file that a program still writes must not hold up the others.
  find look/out -type f -print0 | while IFS= read -r -d '' file; do git add "$file" || echo "not yet: $file"; done
  git commit -qm "Look: $1"
  for try in 1 2 3 4 5; do
    git pull -q --rebase --autostash origin "$branch" && git push -q origin HEAD:"$branch" && return
    sleep 2
  done
}
say "began on $(powershell -c '[Environment]::OSVersion.Version.ToString()')"
powershell -ExecutionPolicy Bypass -File look/first.ps1 > look/out/first.txt 2>&1
say "the desktop"
export CARGO_INCREMENTAL=1
cargo build --locked -p hub-desktop -p hub-test-home > build.log 2>&1; result=$?
tail -c 6000 build.log > look/out/build.txt
say "built: $result"
touch /tmp/did
while :; do
  git pull -q --rebase --autostash origin "$branch"
  for script in $(ls look/do 2>/dev/null | sort -n); do
    grep -qx "$script" /tmp/did && continue
    echo "$script" >> /tmp/did
    case "$script" in
      *stop*) say "stopped"; exit 0 ;;
      *.sh) timeout -k 5 1500 bash "look/do/$script" > "look/out/$script.txt" 2>&1 ;;
      *.ps1) timeout -k 5 300 powershell -ExecutionPolicy Bypass -File "look/do/$script" > "look/out/$script.txt" 2>&1 ;;
    esac
    say "did $script: $?"
  done
  sleep 4
done
