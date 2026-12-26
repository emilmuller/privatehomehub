#!/bin/bash
# Does one script of look/do after the other as they come, until one of them is called "stop".
branch=claude/project-thread-k9fvxa
git config user.name "github-actions[bot]"; git config user.email "41898282+github-actions[bot]@users.noreply.github.com"
git config rebase.autoStash true
git checkout -q -B look-here
export LOOK_OUT="out/$ON"
mkdir -p "look/$LOOK_OUT"
say() { # what happened, and everything new in look/out
  echo "$(date -u +%H:%M:%S) $1" | tee -a "look/$LOOK_OUT/log.txt"
  git status --short | grep -v "look/out" | head -5 >> "look/$LOOK_OUT/log.txt"
  git add -A look/out; git commit -qm "Look: $1 ($ON)"
  for try in 1 2 3 4 5 6 7 8; do
    git pull -q --rebase origin "$branch" && git push -q origin HEAD:"$branch" && return
    sleep $((RANDOM % 4 + 1))
  done
}
say "began on $(powershell -c '[Environment]::OSVersion.Version.ToString()')"
touch /tmp/did
while :; do
  git pull -q --rebase origin "$branch"
  for script in $(ls look/do 2>/dev/null | sort -n); do
    grep -qx "$script" /tmp/did && continue
    echo "$script" >> /tmp/did
    case "$script" in
      *stop*) say "stopped"; exit 0 ;;
      *.sh) timeout 1500 bash "look/do/$script" > "look/$LOOK_OUT/$script.txt" 2>&1 ;;
      *.ps1) timeout 400 powershell -ExecutionPolicy Bypass -File "look/do/$script" > "look/$LOOK_OUT/$script.txt" 2>&1 ;;
    esac
    say "did $script: $?"
  done
  sleep 4
done
