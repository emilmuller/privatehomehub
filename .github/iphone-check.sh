#!/bin/bash
# Checks the crates that an iPhone app needs, and says which of them do not compile for iOS.
set -uo pipefail

# What the app needs for its first version, then what calls and other pages need.
first=(hub-protocol hub-crypto hub-tls hub-reach hub-away hub-release hub-map hub-media hub-passkey hub-messenger hub-client
  hub-words hub-views hub-astronomy hub-sky)
later=(hub-colors hub-dates hub-design hub-diagrams hub-figures hub-format hub-icons hub-written hub-player hub-soundtrack
  hub-meet hub-line hub-sound hub-call hub-audio hub-sockets hub-relay hub-video hub-looks hub-calls hub-call-in)

results=$(mktemp)
note() { echo "$1" | tee -a "$results"; }

known=$(cargo metadata --locked --no-deps --format-version 1)
packages=()
for crate in "${first[@]}" "${later[@]}"; do
  if grep -q "\"name\":\"$crate\"" <<< "$known"; then packages+=(-p "$crate"); else note "gone    $crate"; fi
done

# All at once is much faster. Only if something is wrong, each one says for itself whether it compiles.
echo "::group::all together"
if cargo check --locked --keep-going "${packages[@]}" --target aarch64-apple-ios; then all=yes; else all=no; fi
echo "::endgroup::"
if [ $all = yes ]; then
  names="${packages[*]}"
  note "works   all of them: ${names//-p /}"
else
  for crate in "${packages[@]}"; do
    [ "$crate" = -p ] && continue
    if cargo check --locked --quiet -p "$crate" --target aarch64-apple-ios 2> /dev/null; then said="works  "; else said="FAILS  "; fi
    note "$said $crate"
  done
fi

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
