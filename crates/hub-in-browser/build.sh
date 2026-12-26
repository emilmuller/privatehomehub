#!/bin/bash
# Puts the page into a folder: crates/hub-in-browser/build.sh <folder> [profile]
#
# It needs clang, the target wasm32-unknown-unknown, and wasm-bindgen-cli in the version of Cargo.lock.
set -eo pipefail
into="$(realpath -m "$1")" profile="${2:-web}"
cd "$(dirname "$0")/../.."
version="$(sed -n '/^name = "wasm-bindgen"$/{n;s/.*"\(.*\)"/\1/p}' Cargo.lock)"
bindgen="${WASM_BINDGEN:-wasm-bindgen}"
"$bindgen" --version | grep -qF " $version" || { echo "wasm-bindgen-cli $version is missing" >&2; exit 1; }

# A part of the graphics needs a feature of the compiler that is not stable yet.
export RUSTC_BOOTSTRAP=1 CC_wasm32_unknown_unknown=clang AR_wasm32_unknown_unknown=llvm-ar
cargo build --profile "$profile" --target wasm32-unknown-unknown -p hub-in-browser --lib
mkdir -p "$into"
"$bindgen" --target web --no-typescript --out-dir "$into" \
  "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/$profile/hub_in_browser.wasm"
cp crates/hub-in-browser/page/* "$into"
# So that the page can say how much of it has arrived.
sed -i "s/<html lang=\"en\">/<html lang=\"en\" data-size=\"$(stat -c %s "$into/hub_in_browser_bg.wasm")\">/" "$into/index.html"
