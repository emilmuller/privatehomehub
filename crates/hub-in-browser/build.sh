#!/bin/bash
# Puts the page into a folder: crates/hub-in-browser/build.sh <folder> [profile]
# Only looks for mistakes: crates/hub-in-browser/build.sh --check
#
# It needs clang and the target wasm32-unknown-unknown, and for the page wasm-bindgen-cli in the version of Cargo.lock.
set -eo pipefail
into="$(realpath -m -- "$1")" profile="${2:-web}"
cd "$(dirname "$0")/../.."
# A part of the graphics needs a feature of the compiler that is not stable yet. Many crates look at that, so in the same
# folder as the other programs, each build would begin with nothing.
export RUSTC_BOOTSTRAP=1 CC_wasm32_unknown_unknown=clang AR_wasm32_unknown_unknown=llvm-ar
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/page"
if [ "$1" = --check ]; then
  # Clippy only looks for what `clippy.toml` beside this names, in every crate of ours that the page has in it.
  export CLIPPY_CONF_DIR=crates/hub-in-browser
  exec cargo clippy --locked --keep-going --target wasm32-unknown-unknown -p hub-in-browser -- \
    -A clippy::all -D clippy::disallowed_methods
fi
version="$(sed -n '/^name = "wasm-bindgen"$/{n;s/.*"\(.*\)"/\1/p}' Cargo.lock)"
bindgen="${WASM_BINDGEN:-wasm-bindgen}"
"$bindgen" --version | grep -qF " $version" || { echo "wasm-bindgen-cli $version is missing" >&2; exit 1; }

cargo build --profile "$profile" --target wasm32-unknown-unknown -p hub-in-browser --lib
mkdir -p "$into"
"$bindgen" --target web --no-typescript --out-dir "$into" \
  "$CARGO_TARGET_DIR/wasm32-unknown-unknown/$profile/hub_in_browser.wasm"
cp crates/hub-in-browser/page/* "$into"
# The backgrounds, which the page only gets once somebody has signed in.
cp -r crates/hub-scenes/pictures/scenes "$into"
# So that the page can say how much of it has arrived.
sed -i "s/<html lang=\"en\">/<html lang=\"en\" data-size=\"$(stat -c %s "$into/hub_in_browser_bg.wasm")\">/" "$into/index.html"
