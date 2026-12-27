#!/bin/bash
# Signs in on a page of a new test home, without the internet: crates/hub-in-browser/try/try.sh <page> <pictures>
#
# <page> is what build.sh made. It needs `node` and Playwright, and a user that PostgreSQL accepts, so not root. STEPS and
# AT are in try.mjs.
set -eo pipefail
page="$(realpath "$1")" out="$(realpath -m "$2")" port="${PORT:-7454}" at="${AT_PORT:-7484}"
cd "$(dirname "$0")/../../.."
programs="${CARGO_TARGET_DIR:-target}/debug"
[ -n "$BUILT" ] || cargo build --locked -p hub-test-home -p hub-client --bin homehub-test-home --example browser
mkdir -p "$out"
trap 'kill $(jobs -p) 2>/dev/null; wait' EXIT

"$programs/homehub-test-home" --fresh --data "$out/home" --listen "127.0.0.1:$port" --apps-listen "127.0.0.1:$at" \
  --site "$page" --browsers-here --pretend-weather --no-photo-search > "$out/home.log" 2>&1 &
until grep -q "The test home is ready" "$out/home.log"; do sleep 0.5; kill -0 $! || { tail "$out/home.log"; exit 1; }; done
node crates/hub-in-browser/try/try.mjs "http://localhost:$at/" "127.0.0.1:$port" "$programs/examples/browser" "$out"
