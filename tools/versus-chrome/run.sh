#!/bin/bash
# Runs calls and scores them: run.sh <place for everything> <python with the packages for score.py> [who] [weathers]
#
# The place has the program in `target/release`, `in/niklas.yuv`, `in/speech.wav` and an ffmpeg with libvmaf in `ff/bin`.
set -e
here=$(cd "$(dirname "$0")" && pwd)
cd "$1"
program=target/release/versus-chrome
for weather in ${4:-$($program weathers)}; do
  for who in ${3:-ours chrome best}; do
    out=out/$who-$weather
    mkdir -p "$out"
    rm -rf "${out:?}"/*
    if [ "$who" = ours ]; then
      $program ours "$weather" in/niklas.yuv in/speech.wav "$out" > "$out/log"
    else
      best=$([ "$who" = best ] && echo best || true)
      timeout 150 node "$here/chrome.cjs" $program "$weather" in/niklas.yuv in/speech.wav "$out" $best > "$out/log" 2>&1 \
        || { echo "$who-$weather did not work"; continue; }
    fi
    "$2" "$here/score.py" in/niklas.yuv ff/bin/ffmpeg "$out"
    # It is large.
    rm -f "$out/pictures"
  done
done
