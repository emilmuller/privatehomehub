#!/bin/bash
# Does one script of look/do after the other as they come, until one of them is called "stop". Says every 20 seconds how
# far it is.
. look/say.sh
powershell -ExecutionPolicy Bypass -File look/first.ps1 > "$LOOK_OUT/first.txt" 2>&1
say "the desktop"
touch "$RUNNER_TEMP/did"
while :; do
  newest
  for script in $(ls look/do 2> /dev/null | sort -n); do
    grep -qx "$script" "$RUNNER_TEMP/did" && continue
    echo "$script" >> "$RUNNER_TEMP/did"
    most=240
    case "$script" in
      *stop*) say "stopped"; exit 0 ;;
      *.sh) most=2400; bash "look/do/$script" > "$LOOK_OUT/$script.txt" 2>&1 & ;;
      *.ps1) powershell -ExecutionPolicy Bypass -File "look/do/$script" > "$LOOK_OUT/$script.txt" 2>&1 & ;;
    esac
    job=$!; began=$SECONDS; next=20
    while kill -0 $job 2> /dev/null; do
      sleep 1; took=$((SECONDS - began))
      if [ $took -ge $next ]; then next=$((took + 20)); send "in $script for $took s"; fi
      if [ $took -ge $most ]; then
        say "$script takes too long"
        timeout -k 5 60 powershell -ExecutionPolicy Bypass -File look/stuck.ps1 "$script" > "$LOOK_OUT/$script.stuck.txt" 2>&1
        kill -9 $job; break
      fi
    done
    wait $job; say "did $script: $? after $((SECONDS - began)) s"
  done
  sleep 3
done
