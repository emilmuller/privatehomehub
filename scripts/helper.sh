#!/bin/sh
# Lets the assistant of your Private Home Hub work on this computer, such as a Mac or a Linux computer without the app.
#
#   curl -fsSL https://github.com/emilmuller/privatehomehub/releases/latest/download/helper.sh | sh
#
# It puts one program into ~/.local/bin and starts it. The program shows a code, which you enter in the app under
# Settings > Computers. From then on it starts with the computer. What comes after "sh -s --" goes to that program, such
# as --hub with the address of a hub that isn't on this network.
set -eu

releases=https://github.com/emilmuller/privatehomehub/releases

fail() {
    echo "$1" >&2
    exit 1
}

download() {
    if command -v curl > /dev/null; then curl -fsSL "$1"; else wget -qO- "$1"; fi
}

[ "$(id -u)" != 0 ] || fail "Don't run this as root. Run it as the user whose files the assistant will work with."
case "$(uname -s) $(uname -m)" in
    "Darwin arm64") target=aarch64-apple-darwin ;;
    "Darwin x86_64") target=x86_64-apple-darwin ;;
    "Linux aarch64") target=aarch64-unknown-linux-gnu ;;
    "Linux x86_64") target=x86_64-unknown-linux-gnu ;;
    *) fail "The helper is for macOS and 64-bit Linux. On Windows, install the app." ;;
esac

programs="$HOME/.local/bin"
mkdir -p "$programs"
new=$(mktemp "$programs/homehub-helper.XXXXXX")
trap 'rm -f "$new"' EXIT
echo "Downloading the helper…"
download "$releases/latest/download/homehub-helper-$target.gz" | gunzip > "$new" ||
    fail "The download failed. Check your internet connection and try again."
chmod 755 "$new"
mv "$new" "$programs/homehub-helper"
"$programs/homehub-helper" "$@"
