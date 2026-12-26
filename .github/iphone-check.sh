#!/bin/bash
# Checks each crate that an iPhone app needs, one after the other, and says for each whether it compiles for iOS.
set -uo pipefail

# What the app needs for its first version, then what calls and other pages need.
first=(hub-protocol hub-crypto hub-tls hub-reach hub-away hub-release hub-map hub-media hub-passkey hub-messenger hub-client)
later=(hub-colors hub-dates hub-design hub-diagrams hub-figures hub-format hub-icons hub-written hub-player hub-soundtrack
  hub-meet hub-line hub-sound hub-call hub-audio hub-sockets hub-relay hub-video hub-looks hub-calls hub-call-in)

results=$(mktemp)
note() { echo "$1" | tee -a "$results"; }

for crate in "${first[@]}" "${later[@]}"; do
  if ! cargo metadata --locked --no-deps --format-version 1 | grep -q "\"name\":\"$crate\""; then
    note "gone    $crate"
    continue
  fi
  echo "::group::$crate"
  if cargo check --locked --keep-going -p "$crate" --target aarch64-apple-ios; then said="works  "; else said="FAILS  "; fi
  echo "::endgroup::"
  note "$said $crate"
done

# A check does not link. Only this shows whether something of the system is missing.
for target in aarch64-apple-ios aarch64-apple-ios-sim; do
  echo "::group::link for $target"
  if cargo rustc --locked -p hub-client --lib --crate-type cdylib --target "$target" -- -C link-arg=-framework -C link-arg=Network; then
    said="links  "
  else
    said="FAILS  "
  fi
  echo "::endgroup::"
  note "$said hub-client, $target"
done

echo "=== What came out ==="
cat "$results"
{ echo '```'; cat "$results"; echo '```'; } >> "${GITHUB_STEP_SUMMARY:-/dev/null}"
