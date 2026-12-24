#!/bin/sh
# Puts the hub of Private Home Hub onto this computer, such as a Raspberry Pi, or gives the one that is here the newest
# version. The app for Windows can do the same from another computer, without a terminal.
#
#   curl -fsSL https://github.com/emilmuller/privatehomehub/releases/latest/download/install.sh | sh
#
# It gets the program of the hub, which does everything else: it gets the complete version, checks who made it, and puts
# it into ~/.local/lib/private-home-hub. What comes after "sh -s --" goes to `homehub-server install`.
set -eu

releases=https://github.com/emilmuller/privatehomehub/releases

fail() {
    echo "$1" >&2
    exit 1
}

download() {
    if command -v curl > /dev/null; then curl -fsSL "$1"; else wget -qO- "$1"; fi
}

[ "$(uname -s)" = Linux ] || fail "This is for computers with Linux. The app for Windows sets up a hub on Windows."
[ "$(id -u)" != 0 ] || fail "Run this as the user that the hub should belong to, and not as root. It needs no administrator."
case "$(uname -m) $(getconf LONG_BIT)" in
    "aarch64 64") target=aarch64-unknown-linux-gnu ;;
    "x86_64 64") target=x86_64-unknown-linux-gnu ;;
    *) fail "The hub needs a 64-bit system, such as Raspberry Pi OS (64-bit)." ;;
esac

folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
echo "Getting the hub …"
download "$releases/latest/download/homehub-server-$target.gz" | gunzip > "$folder/homehub-server" ||
    fail "The hub could not be fetched. Look whether this computer reaches the internet, and try once more."
chmod +x "$folder/homehub-server"
"$folder/homehub-server" install "$@"
