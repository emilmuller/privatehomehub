#!/bin/bash
# Signs in to a new test home with a page, without the internet: crates/hub-in-browser/try/try.sh <page> <pictures>
#
# <page> is what build.sh made. It needs the programs `iroh-relay` (cargo install iroh-relay --features server), `node`
# and Playwright, and a user that PostgreSQL accepts, so not root. STEPS and AT are in try.mjs.
set -eo pipefail
page="$(realpath "$1")" out="$(realpath -m "$2")" port="${PORT:-7454}"
cd "$(dirname "$0")/../../.."
programs="${CARGO_TARGET_DIR:-target}/debug" relay="http://127.0.0.1:3340"
[ -n "$BUILT" ] || cargo build -p hub-test-home -p hub-client --bin homehub-test-home --example browser
mkdir -p "$out"
trap 'kill $(jobs -p) 2>/dev/null; wait' EXIT

printf 'enable_metrics = false\nhttp_bind_addr = "%s"\nenable_quic_addr_discovery = false\n' "${relay#http://}" > "$out/relay.toml"
"${IROH_RELAY:-iroh-relay}" --dev -c "$out/relay.toml" > "$out/relay.log" 2>&1 &
"$programs/homehub-test-home" --fresh --data "$out/home" --listen "127.0.0.1:$port" --relay "$relay" \
  --pretend-weather --no-photo-search > "$out/home.log" 2>&1 &
until grep -q "The test home is ready" "$out/home.log"; do sleep 0.5; kill -0 $! || exit 1; done
node crates/hub-in-browser/try/try.mjs "$page" "127.0.0.1:$port" "$relay" "$programs/examples/browser" "$out"
