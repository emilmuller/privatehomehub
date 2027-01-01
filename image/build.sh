#!/bin/bash
# Makes a whole system with the hub in it, as a file that somebody writes onto a card: Debian, which keeps itself up to
# date, and the programs of the hub, which installs itself at the first start. See README.md.
#
# It runs as root in a Debian 13 that has the same kind of processor as the board.
set -euo pipefail

usage="usage: build.sh <board> <folder with the programs of the hub> <file for the result>"
board=${1:?$usage} programs=$(realpath "${2:?$usage}") result=$(realpath "${3:?$usage}")
here=$(dirname "$(realpath "$0")")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export DEBIAN_FRONTEND=noninteractive LC_ALL=C.UTF-8

say() { printf '\n== %s ==\n' "$*"; }

# Adds settings to a U-Boot that has some already, and fails if it doesn't take one of them.
add_settings() { # <file>
    scripts/kconfig/merge_config.sh -m .config "$1" > /dev/null
    make -s olddefconfig
    grep -E '^CONFIG_|^# CONFIG_.* is not set$' "$1" | while read -r line; do
        name=$(grep -oE 'CONFIG_[A-Z0-9_]+' <<< "$line" | head -1)
        case "$line" in
            \#*) ! grep -q "^$name=" .config ;;
            *) grep -qxF "$line" .config ;;
        esac || { echo "U-Boot doesn't take: $line" >&2; exit 1; }
    done
}

. "$here/boards/$board/board.sh"

say "Getting what builds it"
apt-get update -q
apt-get install -yq --no-install-recommends ca-certificates cpp device-tree-compiler dosfstools e2fsprogs fdisk git \
    mmdebstrap mtools patch systemd-repart uuid-runtime xz-utils "${build_packages[@]}" > /dev/null
get_sources

say "Describing the board to Linux"
make_device_tree "$work/board.dtb"

say "Building the program that starts it"
mkdir -p "$work/boot-loader/start"
boot_loader "$work/boot-loader"

say "Installing Debian"
packages=(
    # Starts it, and goes back to the version before if a new one doesn't start.
    linux-image-arm64 initramfs-tools zstd systemd-boot systemd-boot-efi systemd-repart
    systemd systemd-sysv systemd-resolved systemd-timesyncd systemd-zram-generator udev dbus libpam-systemd
    # These three also for the move from the card, see system/usr/lib/homehub/move-in.
    dosfstools e2fsprogs fdisk
    iproute2 kmod
    ca-certificates unattended-upgrades apt-utils
    # Devices that are new talk with Bluetooth, if there is some.
    bluez
    # The hub asks these for disks that somebody plugs in, such as for backups.
    udisks2 polkitd exfatprogs
    # For the assistant, when a page on the internet has to be used and not only read.
    chromium chromium-sandbox fonts-liberation fonts-noto-color-emoji
    # For whoever wants to look around.
    openssh-server less nano procps usbutils
)
root="$work/root"
mirror=https://deb.debian.org/debian
debian() {
    rm -rf "$root"
    mmdebstrap --variant=minbase --format=directory --include="$(IFS=,; echo "${packages[*]}")" \
        --aptopt='Acquire::Retries "5"' \
        --essential-hook="cp -r --no-preserve=ownership '$here/system/.' \"\$1\"" \
        trixie "$root" \
        "deb $mirror trixie main non-free-firmware" \
        "deb $mirror trixie-updates main non-free-firmware" \
        "deb https://deb.debian.org/debian-security trixie-security main non-free-firmware"
}
# With hundreds of files to get, one of them fails now and then.
debian || debian || debian

say "Putting the hub into it"
mkdir -p "$root/usr/share/homehub" "$root/usr/lib/homehub/device-tree/$(dirname "$device_tree")" "$root/boot/efi" "$root/media/setup"
cp -r "$here/setup" "$root/usr/share/homehub/setup"
printf '{"board": "%s"}\n' "$board" > "$root/usr/share/homehub/setup/card.json"
cp -r "$programs" "$root/usr/lib/homehub/programs"
chmod -R u=rwX,go=rX "$root/usr/lib/homehub/programs"
cp "$work/board.dtb" "$root/usr/lib/homehub/device-tree/$device_tree"

start=$(uuidgen) setup=$(uuidgen) system=$(uuidgen)
echo "$device_tree" > "$root/etc/kernel/devicetree"
echo "root=PARTUUID=$system rootwait $consoles loglevel=4 fsck.repair=yes panic=10" > "$root/etc/kernel/cmdline"
cat > "$root/etc/fstab" << END
PARTUUID=$system / ext4 noatime,errors=remount-ro,x-systemd.growfs 0 1
# Only there while somebody needs it, so that it isn't harmed when the power goes.
PARTUUID=$start /boot/efi vfat umask=0077,nofail,x-systemd.automount,x-systemd.idle-timeout=1min 0 2
PARTUUID=$setup /media/setup vfat ro,umask=0077,nofail,x-systemd.automount,x-systemd.idle-timeout=1min 0 0
END
echo homehub > "$root/etc/hostname"
printf '127.0.0.1 localhost\n127.0.1.1 homehub\n::1 localhost ip6-localhost ip6-loopback\n' > "$root/etc/hosts"
printf '\\e{bold}Private Home Hub\\e{reset}\n\nAddress of this computer: \\4\n\n' > "$root/etc/issue"

run() { chroot "$root" /usr/bin/env PATH=/usr/sbin:/usr/bin:/sbin:/bin SYSTEMD_RELAX_ESP_CHECKS=1 "$@"; }
mount -t proc proc "$root/proc"
mount --bind /dev "$root/dev"
# It has to be a file system of its own, like on the card. Otherwise what is written there says that it is below /boot/efi.
mount -t tmpfs -o mode=755 start "$root/boot/efi"
trap 'umount "$root/boot/efi" "$root/dev" "$root/proc" || true; rm -rf "$work"' EXIT
run systemctl enable -q systemd-networkd systemd-resolved systemd-timesyncd systemd-time-wait-sync \
    homehub-first-start homehub-key homehub-move-in
# Nobody is there to answer what it asks at the first start.
run systemctl mask -q systemd-firstboot
run systemctl disable -q ssh.service ssh.socket
run bootctl install --esp-path=/boot/efi --no-variables --entry-token=literal:homehub --make-entry-directory=yes
printf 'timeout 0\neditor no\n' > "$root/boot/efi/loader/loader.conf"
for linux in "$root"/boot/vmlinuz-*; do
    version=${linux##*/vmlinuz-}
    run kernel-install add "$version" "/boot/vmlinuz-$version" "/boot/initrd.img-$version"
    run lsinitramfs "/boot/initrd.img-$version" > "$work/initrd.list"
    "$here/drivers.py" "$work/board.dtb" "$linux" "$root/usr/lib/modules/$version" "$work/initrd.list" \
        "${drivers[@]}"
done
cp -a "$root/boot/efi" "$work/start"
cp -r "$work/boot-loader/start/." "$work/start/"
if [ -n "$(type -t make_direct_start)" ]; then make_direct_start "$work/start"; fi
umount "$root/boot/efi" "$root/dev" "$root/proc"
trap 'rm -rf "$work"' EXIT
cp -a "$work/start/." "$root/boot/efi"

# What must not be the same on every card.
rm -f "$root"/boot/efi/loader/random-seed "$root"/var/lib/systemd/random-seed "$root"/etc/ssh/ssh_host_* \
    "$root"/var/lib/dbus/machine-id
echo uninitialized > "$root/etc/machine-id"
rm -rf "$root"/var/lib/apt/lists/* "$root"/var/cache/apt/*.bin "$root"/var/log/*.log
ln -sf ../run/systemd/resolve/stub-resolv.conf "$root/etc/resolv.conf"
cat "$root"/boot/efi/loader/entries/*.conf
sed -nE 's/^(linux|initrd|devicetree) +//p' "$root"/boot/efi/loader/entries/*.conf | while read -r file; do
    [ -f "$root/boot/efi$file" ] || { echo "The card wouldn't start: $file isn't there" >&2; exit 1; }
done
find "$root/boot/efi" -type f -printf '%s %P\n'
# The first version that it has started for sure is this one, so there is nothing to go back to yet.
for entry in "$root"/boot/efi/loader/entries/*+*.conf; do mv "$entry" "${entry%+*}.conf"; done

say "Making the card"
mkdir "$work/partitions"
for one in "$here"/partitions/*.conf; do
    sed "s|@BOOT_LOADER@|$work/boot-loader/second|; s|@START@|$start|; s|@SETUP@|$setup|; s|@SYSTEM@|$system|" "$one" \
        > "$work/partitions/$(basename "$one")"
done
rm -f "$result"
# U-Boot doesn't read a file system with bigger sectors than the card has.
systemd-repart --empty=create --size=auto --sector-size=512 --offline=yes --dry-run=no --copy-source="$root" \
    --definitions="$work/partitions" "$result"
# Windows makes the table fit the disk as soon as it sees one that somebody has written with any program. It takes the list of
# partitions to be in the 32 sectors before the first one that can be used, and that is only true with this number. Otherwise
# Linux and U-Boot find no partitions afterwards. Our app makes it fit itself, see `table.rs` in `hub-setup`.
sfdisk --dump "$result" | sed 's/^first-lba:.*/first-lba: 34/' > "$work/table"
sfdisk -q --wipe never "$result" < "$work/table"
number=$(sfdisk --dump "$result" | sed -n 's/^.*[^0-9]\([0-9]*\) : .*name="START".*/\1/p')
sfdisk -q --part-type "$result" "${number:?}" C12A7328-F81F-11D2-BA4B-00A0C93EC93B
# Home Assistant OS looks at what has this name when it starts, see "From a USB stick" in README.md.
setup_at=$(sfdisk --dump "$result" | sed -n 's/.*start= *\([0-9]*\),.*name="HOMEHUB".*/\1/p')
mlabel -i "$result@@$((setup_at * 512))" ::CONFIG
dd if="$work/boot-loader/first" of="$result" bs=4k seek=$((first_at / 4096)) conv=notrunc status=none
ls -l "$result"
