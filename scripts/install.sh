#!/bin/sh
# Puts the hub of Private Home Hub onto this computer, such as a Raspberry Pi, or gives the one that is here the newest
# version. The app for Windows can do the same from another computer, without a terminal.
#
#   curl -fsSL https://github.com/emilmuller/privatehomehub/releases/latest/download/install.sh | sh
#
# It gets the program of the hub, which does everything else: it gets the complete version, checks who made it, puts it
# into /opt/private-home-hub, and gives the hub an account of its own, so that no other program can read its data. That
# needs sudo. What comes after "sh -s --" goes to `homehub-server install`. With --user, the hub runs in your own account
# and needs no sudo.
set -eu

releases=https://github.com/emilmuller/privatehomehub/releases

fail() {
    echo "$1" >&2
    exit 1
}

download() {
    if command -v curl > /dev/null; then curl -fsSL "$1"; else wget -qO- "$1"; fi
}

[ "$(uname -s)" = Linux ] || fail "This installer is for Linux. On Windows, install the app and set up the hub there."
case "$(uname -m) $(getconf LONG_BIT)" in
    "aarch64 64") target=aarch64-unknown-linux-gnu ;;
    "x86_64 64") target=x86_64-unknown-linux-gnu ;;
    *) fail "The hub requires a 64-bit system, such as Raspberry Pi OS (64-bit)." ;;
esac

folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
echo "Downloading the hub…"
download "$releases/latest/download/homehub-server-$target.gz" | gunzip > "$folder/homehub-server" ||
    fail "The download failed. Check your internet connection and try again."
chmod +x "$folder/homehub-server"
sudo=sudo
[ "$(id -u)" != 0 ] || sudo=
for word in "$@"; do
    [ "$word" != --user ] || sudo=
done
[ -z "$sudo" ] || command -v sudo > /dev/null || fail "Run this as root, or install sudo."
$sudo "$folder/homehub-server" install "$@"
