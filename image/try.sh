#!/bin/bash
# Starts a finished card on a simulated computer and checks what nobody wants to find out at home: that the hub installs
# itself, that the system uses the whole card, and that it goes back by itself when a new version doesn't start.
#
# The simulated computer is another one than the board, so this doesn't try what the board's own U-Boot and description
# do. Everything after that is the same.
set -euo pipefail

usage="usage: try.sh <card> <folder for what the computer says>"
card=$(realpath "${1:?$usage}") logs=$(realpath "${2:?$usage}")
here=$(dirname "$(realpath "$0")")
work=$(mktemp -d)
computer=
trap '[ -z "$computer" ] || kill "$computer" 2> /dev/null; rm -rf "$work"' EXIT
export DEBIAN_FRONTEND=noninteractive LC_ALL=C.UTF-8

say() { printf '\n== %s ==\n' "$*"; }
fail() { echo "FAILED: $*" >&2; tail -c 3000 "$logs/console.log" >&2; exit 1; }

say "Getting what runs it"
apt-get update -q
apt-get install -yq --no-install-recommends bc bison ca-certificates device-tree-compiler fdisk flex gcc git jq \
    libc6-dev libgnutls28-dev libssl-dev make mtools openssh-client python3-dev python3-pyelftools python3-setuptools \
    qemu-efi-aarch64 qemu-system-arm swig uuid-dev > /dev/null

say "Building U-Boot for the simulated computer"
. "$here/boards/green/board.sh"
git clone -q --depth 1 --branch "$u_boot" https://github.com/u-boot/u-boot "$work/u-boot"
(
    cd "$work/u-boot"
    make -s qemu_arm64_defconfig
    printf '%s\n' CONFIG_MMC=y CONFIG_MMC_PCI=y CONFIG_MMC_SDHCI=y CONFIG_MMC_SDHCI_SDMA=y \
        '# CONFIG_ENV_IS_IN_FLASH is not set' > more
    scripts/kconfig/merge_config.sh -m .config "$here/boards/green/u-boot.config" more > /dev/null
    make -s olddefconfig
    make -s -j"$(nproc)"
)

say "Writing the card"
cp --sparse=always "$card" "$work/card"
truncate -s 16G "$work/card"
offset() { sfdisk --json "$card" | jq ".partitiontable.partitions[] | select(.name == \"$1\") | .start * 512"; }
start="$work/card@@$(offset START)"
ssh-keygen -q -t ed25519 -N '' -f "$work/key"
mcopy -i "$work/card@@$(offset HOMEHUB)" "$work/key.pub" ::/ssh-key.pub
# It shouldn't tell anybody on the internet that it exists.
echo '--unlisted --homes-only-here' | mcopy -i "$work/card@@$(offset HOMEHUB)" - ::/options.txt
entry=$(mdir -b -i "$start" ::/loader/entries)
mcopy -i "$start" "$entry" "$work/entry"
sed -i '/^devicetree/d; s/console=[^ ]*//g; s/^options.*/& console=ttyAMA0/' "$work/entry"
mcopy -o -i "$start" "$work/entry" "$entry"

: > "$logs/console.log"
qemu-system-aarch64 -M virt -cpu cortex-a55 -smp 4 -m 2G -display none -bios "$work/u-boot/u-boot.bin" \
    -drive "file=$work/card,format=raw,if=none,id=card" -device sdhci-pci -device sd-card,drive=card \
    -netdev user,id=home,hostfwd=tcp:127.0.0.1:2222-:22 -device virtio-net-pci,netdev=home,romfile= \
    -serial "file:$logs/console.log" &
computer=$!

on() {
    ssh -q -i "$work/key" -p 2222 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ConnectTimeout=5 \
        root@127.0.0.1 "$@"
}
# A simulated computer is many times slower than a real one.
wait_for() { # <seconds> <what> <command>...
    local since=$SECONDS
    until "${@:3}"; do
        kill -0 "$computer" 2> /dev/null || fail "the computer is off"
        [ $((SECONDS - since)) -lt "$1" ] || fail "no $2 after $1 s"
        sleep 3
    done
    echo "$2 after $((SECONDS - since)) s"
}
boot_id() { on cat /proc/sys/kernel/random/boot_id; }
restart() {
    before=$(boot_id)
    on systemctl reboot || true
    has_restarted() { local now; now=$(boot_id) && [ "$now" != "$before" ]; }
    wait_for "$1" "sign-in after the restart" has_restarted
}

say "Starting it for the first time"
wait_for 600 "sign-in" on true
trap '[ -z "$computer" ] || { on journalctl -b --no-pager > "$logs/journal.log" || true; kill "$computer"; }; rm -rf "$work"' EXIT
on 'cat /etc/debian_version; uname -r; df -h / | tail -1; bootctl status --no-pager | head -30' || true
[ "$(on df --output=size -BG / | tail -1 | tr -dc 0-9)" -ge 14 ] || fail "the system doesn't use the whole card"
is_installed() { on '! test -e /usr/lib/homehub/programs'; }
wait_for 1500 "installed hub" is_installed
on 'ls /opt/private-home-hub/bin; systemctl --failed --no-legend --no-pager'
[ -z "$(on systemctl --failed --no-legend)" ] || fail "something in the system has failed"
on grep -q homehub: /run/issue.d/homehub.issue || fail "the screen doesn't show the link for the owner"
! on journalctl --no-pager | grep -q "homehub:[A-Za-z0-9]" || fail "the link for the owner is in the log"

say "A new version of Linux that starts"
on 'update-initramfs -u > /dev/null 2>&1; bootctl list --no-pager | head; ls /boot/efi/loader/entries'
on 'ls /boot/efi/loader/entries' | grep -q '+3.conf$' || fail "a new version isn't on trial"
on "sed -i '/^devicetree/d; s/console=[^ ]*//g; s/^options.*/& console=ttyAMA0/' /boot/efi/loader/entries/*.conf"
restart 900
# Debian has a plus in its version names too, so only the one with the tries counts.
is_blessed() { ! on ls /boot/efi/loader/entries | grep -q '+[0-9][-0-9]*\.conf$'; }
wait_for 300 "proof that it works" is_blessed

say "A new version of Linux that doesn't start"
on 'cd /boot/efi/loader/entries; for e in *.conf; do
    sed "s/^version .*/version 9999/; s/^title .*/title broken/; s/PARTUUID=/&0/" "$e" > homehub-9999+3.conf; done
    ls; grep -h ^version *.conf'
restart 1500
on 'cat /proc/cmdline; ls /boot/efi/loader/entries'
! on cat /proc/cmdline | grep -q PARTUUID=0 || fail "it runs with the broken version"
on 'ls /boot/efi/loader/entries' | grep -q '9999+0-3.conf$' || fail "it hasn't tried three times"
wait_for 600 "the hub after that" on 'systemctl is-active --quiet private-home-hub || systemctl list-units --no-legend "*hub*" | grep -q running'

say "All of it works"
