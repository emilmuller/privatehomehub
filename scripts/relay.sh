#!/bin/sh
# Turns a Linux server with a public IP address into a relay for your Private Home Hub, or gives the relay that is here
# the newest version. Your hub and your devices find each other through it when you're away from home. The smallest server
# that a provider has is enough.
#
#   curl -fsSL https://github.com/emilmuller/privatehomehub/releases/latest/download/relay.sh | sudo sh
#
# It gets one program, which does the rest: it goes to /opt/private-home-hub-relay, starts with the server, gets a
# certificate from Let's Encrypt, and updates automatically. In the end it shows the address to enter in the app. What
# comes after "sh -s --" goes to `homehub-relay install`, such as --host with a domain name. The app shows a command with
# --secret, so that the hub knows the address of the relay already.
#
# If the provider has a firewall, it must allow TCP ports 80 and 443 and UDP port 7842.
set -eu

releases=https://github.com/emilmuller/privatehomehub/releases

fail() {
    echo "$1" >&2
    exit 1
}

download() {
    if command -v curl > /dev/null; then curl -fsSL --retry 5 "$1"; else wget -qO- "$1"; fi
}

[ "$(uname -s)" = Linux ] || fail "The relay is for Linux servers."
[ "$(id -u)" = 0 ] || fail "Run this with sudo."
case "$(uname -m) $(getconf LONG_BIT)" in
    "aarch64 64") target=aarch64-unknown-linux-gnu ;;
    "x86_64 64") target=x86_64-unknown-linux-gnu ;;
    *) fail "The relay requires a 64-bit system." ;;
esac

folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
echo "Downloading the relay…"
download "$releases/latest/download/homehub-relay-$target.gz" | gunzip > "$folder/homehub-relay" ||
    fail "The download failed. Check the internet connection and try again."
chmod +x "$folder/homehub-relay"
"$folder/homehub-relay" install "$@"
