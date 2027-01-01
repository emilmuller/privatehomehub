#!/bin/bash
# Starts a finished card on a simulated computer and checks what nobody wants to find out at home: that the hub installs
# itself, that it belongs to the app that has prepared the card, that the system uses the whole card, that whoever
# develops the hub can replace it from another computer, that Linux goes back by itself when a new version doesn't start,
# and that everything can move from the card into the computer. With `own`, the app has asked for that before the first
# start, so the card only brings the hub into the computer. With `stick`, the same comes from a USB stick, and the
# computer starts as Home Assistant OS left it.
#
# The simulated computer is another one than the board, so this doesn't try what the board's own U-Boot and description
# do. Everything after that is the same.
set -euo pipefail

usage="usage: try.sh <card> <folder for what the computer says> <folder with the programs of the hub> [own | stick]"
way=${4:-card}
card=$(realpath "${1:?$usage}") logs=$(realpath "${2:?$usage}") programs=$(realpath "${3:?$usage}")
here=$(dirname "$(realpath "$0")")
work=$(mktemp -d)
computer=
trap '[ -z "$computer" ] || kill "$computer" 2> /dev/null; rm -rf "$work"' EXIT
export DEBIAN_FRONTEND=noninteractive LC_ALL=C.UTF-8

sign_in=(-q -i "$work/key" -p 2222 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ConnectTimeout=30
    -o ServerAliveInterval=10 -o ServerAliveCountMax=6 root@127.0.0.1)

say() { printf '\n== %s ==\n' "$*"; }
fail() {
    echo "FAILED: $*" >&2
    tail -c 3000 "$logs/console.log" >&2
    [ -z "$computer" ] || timeout 60 ssh "${sign_in[@]}" journalctl -b --no-pager -n 300 >&2 || true
    exit 1
}

say "Getting what runs it"
apt-get update -q
apt-get install -yq --no-install-recommends bc bison ca-certificates device-tree-compiler dosfstools e2fsprogs fdisk flex gcc git \
    jq libc6-dev libgnutls28-dev libssl-dev make mtools openssh-client python3-dev python3-pyelftools python3-setuptools \
    qemu-efi-aarch64 qemu-system-arm swig uuid-dev zstd > /dev/null

say "Building U-Boot for the simulated computer"
. "$here/boards/green/board.sh"
git clone -q --depth 1 --branch "$u_boot" https://github.com/u-boot/u-boot "$work/u-boot"
# The simulated storage doesn't write into the memory itself. It stops for ever when it has to write more than 512 KiB to an
# address that is a multiple of that, because it takes its own pause for a transfer that is still going on, see SDHC_SYSAD
# in hw/sd/sdhci.c of QEMU. Whether that happens depends on where a file has its place.
printf '%s\n' CONFIG_MMC=y CONFIG_CMD_MMC=y CONFIG_MMC_PCI=y CONFIG_MMC_SDHCI=y '# CONFIG_MMC_SDHCI_SDMA is not set' \
    '# CONFIG_ENV_IS_IN_FLASH is not set' > "$work/simulated.config"
build_u_boot() { # <file for the result> <settings>...
    (
        cd "$work/u-boot"
        make -s qemu_arm64_defconfig
        scripts/kconfig/merge_config.sh -m .config "${@:2}" "$work/simulated.config" > /dev/null
        make -s olddefconfig
        make -s -j"$(nproc)"
        cp u-boot.bin "$1"
    )
}
build_u_boot "$work/ours.bin" "$here/boards/green/u-boot.config"
u_boot_at_start="$work/ours.bin"

say "Writing the card"
cp --sparse=always "$card" "$work/card"
truncate -s 16G "$work/card"
offset() { sfdisk --json "$card" | jq ".partitiontable.partitions[] | select(.name == \"$1\") | .start * 512"; }
start="$work/card@@$(offset START)"
ssh-keygen -q -t ed25519 -N '' -f "$work/key"
mcopy -i "$work/card@@$(offset HOMEHUB)" "$work/key.pub" ::/ssh-key.pub
# It shouldn't tell anybody on the internet that it exists.
echo '--unlisted --homes-only-here' | mcopy -i "$work/card@@$(offset HOMEHUB)" - ::/options.txt
# As the app does it.
secret=$(head -c 32 /dev/urandom | basenc --base64url -w 0 | tr -d =)
printf %s "$secret" | mcopy -i "$work/card@@$(offset HOMEHUB)" - ::/owner.txt
mtype -i "$work/card@@$(offset HOMEHUB)" ::/card.json
[ "$way" = card ] || mcopy -i "$work/card@@$(offset HOMEHUB)" /dev/null ::/own-storage.txt
entry=$(mdir -b -i "$start" ::/loader/entries)
mcopy -i "$start" "$entry" "$work/entry"
sed -i '/^devicetree/d; s/console=[^ ]*//g; s/^options.*/& console=ttyAMA0 systemd.setenv=HOMEHUB_STORAGE=SD/' "$work/entry"
mcopy -o -i "$start" "$work/entry" "$entry"

# When it's told to forget what is on it, a simulated storage writes all of it instead, which takes longer than an hour.
forget_nothing='for disk in /sys/block/mmcblk*; do echo 0 > "$disk/queue/discard_max_bytes"; done'
system="$work/card?offset=$(offset homehub)" settings=/etc/systemd/system/homehub-move-in.service.d
printf '[Service]\nExecStartPre=/bin/sh -c '"'%s'"'\n' "${forget_nothing//\$/\$\$}" > "$work/simulated.conf"
printf '%s\n' "mkdir $settings" "cd $settings" "write $work/simulated.conf simulated.conf" > "$work/settings"
debugfs -w -f "$work/settings" "$system" > /dev/null
debugfs -R "cat $settings/simulated.conf" "$system" | grep . || fail "the settings of the simulated computer aren't on the card"

# The storage inside the computer, with something on it that nobody needs any more.
truncate -s 32G "$work/own"
printf '%s\n' label:gpt 'start=16M, size=64M, type=uefi, name=hassos-boot' 'size=1G, name=hassos-system0' \
    'name=hassos-data' | sfdisk -q "$work/own"
mkfs.ext4 -qF -L hassos-data -E "offset=$((1200 * 1024 * 1024))" "$work/own" 20G
# A disk that somebody plugs in, as it comes from the shop.
truncate -s 1G "$work/disk"
mkfs.vfat -n BACKUP "$work/disk" > /dev/null

if [ "$way" = stick ]; then
    say "Making the computer start as Home Assistant OS left it"
    ha="$work/ha/buildroot-external"
    get home-assistant/operating-system "$home_assistant_os" "$work/ha" /buildroot-external/board/nabucasa/green/ \
        /buildroot-external/bootloader/
    # In the same order as the Green: a card, its own storage, and then USB.
    echo 'CONFIG_BOOTCOMMAND="setenv boot_targets mmc1 mmc0 nvme scsi usb; bootflow scan -lb"' > "$work/order.config"
    build_u_boot "$work/theirs.bin" "$ha/bootloader/uboot.config" "$ha/board/nabucasa/green/uboot.config" "$work/order.config"
    u_boot_at_start="$work/theirs.bin"
    # The memory begins somewhere else here than in the Green.
    sed 's/@PLACE@/0x48000000/' "$here/start.cmd" > "$work/start.cmd"
    pack_script "$work/start.cmd" "$work/boot.scr"
    "$here/as-linux.py" "$work/ours.bin" "$work/u-boot.img"
    mcopy -o -i "$start" "$work/boot.scr" "$work/u-boot.img" ::/
    boot="$work/own@@$((16 * 1024 * 1024))"
    mformat -i "$boot" -v hassos-boot -T $((64 * 2048)) ::
    pack_script "$ha/board/nabucasa/green/uboot-boot.ush" "$work/boot-ha.scr"
    mcopy -i "$boot" "$work/boot-ha.scr" ::/boot.scr
fi

: > "$logs/console.log"
# It sees the card first, like the board.
turn_on() { # [without the card]
    # Whatever it has written is here as soon as this knows it, also when its power goes, so nothing has to wait for the real
    # disk.
    local card=() disk=format=raw,if=none,cache=unsafe
    if [ $# != 0 ]; then
        :
    elif [ "$way" = stick ]; then
        card=(-drive "file=$work/card,$disk,id=card" -device "usb-storage,drive=card,removable=on")
    else
        card=(-drive "file=$work/card,$disk,id=card" -device "sd-card,drive=card,bus=pcie.0/slot/sd-bus")
    fi
    qemu-system-aarch64 -M virt -cpu cortex-a55 -smp 4 -m 2G -display none -bios "$u_boot_at_start" \
        -device sdhci-pci,id=inside -drive "file=$work/own,$disk,id=own" \
        -device sd-card,drive=own,bus=pcie.0/inside/sd-bus -device sdhci-pci,id=slot \
        -device qemu-xhci -drive "file=$work/disk,$disk,id=disk" -device usb-storage,drive=disk,removable=on \
        "${card[@]}" -netdev user,id=home,hostfwd=tcp:127.0.0.1:2222-:22 -device virtio-net-pci,netdev=home,romfile= \
        -chardev "file,id=console,path=$logs/console.log,append=on" -serial chardev:console &
    computer=$!
}
turn_off() { kill "$computer"; wait "$computer" || true; }

# A computer that restarts doesn't always say goodbye.
on() { ssh "${sign_in[@]}" "$@"; }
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
# A sign-in from here that didn't work out is a failed session.
nothing_has_failed() {
    local failed
    failed=$(on systemctl --failed --no-legend --no-pager --type=service,mount,automount,socket,timer,swap,device)
    [ -z "$failed" ] || fail "something in the system has failed: $failed"
}
boot_id() { on cat /proc/sys/kernel/random/boot_id; }
restart() {
    before=$(boot_id)
    on systemctl reboot || true
    has_restarted() { local now; now=$(boot_id) && [ "$now" != "$before" ]; }
    wait_for "$1" "sign-in after the restart" has_restarted
}

if [ "$way" = stick ]; then
    # It can't get further than this, because the simulated computer isn't a Green.
    starts_home_assistant() { grep -aq "boot devtype: mmc" "$logs/console.log"; }
    say "Home Assistant starts while the stick is in the computer"
    turn_on
    wait_for 120 "start of Home Assistant" starts_home_assistant
    turn_off
    say "It starts too when it should start from the stick once and there is none"
    mkdir "$work/stick-start" "$work/ha-start"
    mcopy -s -i "$start" ::/boot.scr ::/u-boot.img ::/from-home-assistant "$work/stick-start/"
    mcopy -i "$boot" ::/boot.scr "$work/ha-start/"
    sh "$work/stick-start/from-home-assistant/start-from-stick" "$work/stick-start" "$work/ha-start"
    mcopy -o -i "$boot" "$work"/ha-start/* ::/
    : > "$logs/console.log"
    turn_on without the card
    wait_for 120 "start of Home Assistant" starts_home_assistant
    turn_off
    ! mdir -b -i "$boot" ::/ | grep -q homehub-once || fail "it would try the stick again and again"
    mcopy -o -i "$boot" "$work/ha-start/homehub-once" ::/
    : > "$logs/console.log"
fi

if [ "$way" = stick ]; then
    say "Linux starts from the stick without our U-Boot, and nothing gets installed"
    at_start() { sh "$work/stick-start/from-home-assistant/start-from-stick" "$@" "$work/stick-start" "$work/ha-start"; }
    at_start --direct
    mcopy -o -i "$boot" "$work"/ha-start/homehub-* ::/
    # The same script for this computer, which describes itself.
    tail -c +73 "$work/stick-start/from-home-assistant/direct.scr" \
        | sed 's/^\( *if load .*\) [^ ]*\.dtb;/\1 none;/; s/console=[^ ]*//g; s/homehub\.stay/& console=ttyAMA0/' > "$work/direct.cmd"
    pack_script "$work/direct.cmd" "$work/direct.scr"
    mcopy -o -i "$start" "$work/direct.scr" ::/from-home-assistant/
    turn_on
    wait_for 600 "sign-in" on true
    on 'grep homehub.stay /proc/cmdline && bootctl status 2> /dev/null | head -5; systemctl is-system-running --wait' || true
    on grep -q homehub.stay /proc/cmdline || fail "it has started in another way"
    on '! systemctl is-active homehub-move-in homehub-first-start && [ -e /media/setup/own-storage.txt ]' \
        || fail "it installs the hub"
    nothing_has_failed
    : > "$logs/console.log"
    on systemctl reboot || true
    wait_for 300 "start of Home Assistant after that" starts_home_assistant
    turn_off
    at_start
    [ ! -e "$work/ha-start/homehub-direct" ] || fail "it would start that way again"
    mcopy -o -i "$boot" "$work/ha-start/homehub-once" ::/
    : > "$logs/console.log"
fi

say "Starting it for the first time"
turn_on
if [ "$way" = stick ]; then
    say "The power goes while the hub installs itself"
    is_copying() { on 'findmnt /run/move-in/new && [ "$(df --output=used -BM /run/move-in/new | tail -1 | tr -dc 0-9)" -gt 300 ]'; }
    wait_for 2400 "copy" is_copying
    turn_off
    turn_on
fi
if [ "$way" != card ]; then
    least=28
    # Only that one is as big.
    is_inside() {
        ! tail -c 100 "$logs/console.log" | grep -aq 'HAOS> ' || fail "nothing to start was found"
        on "lsblk -bnso TYPE,SIZE \"\$(findmnt -no SOURCE /)\" | grep -q \"^disk *$((32 * 1024 ** 3))\$\""
    }
    wait_for 5400 "start from the computer's own storage" is_inside
else
    least=14
    wait_for 600 "sign-in" on true
fi
trap '[ -z "$computer" ] || { on journalctl -b --no-pager > "$logs/journal.log" || true; kill "$computer"; }; rm -rf "$work"' EXIT
on 'cat /etc/debian_version; uname -r; df -h / | tail -1; bootctl status --no-pager | head -30' || true
[ "$(on df --output=size -BG / | tail -1 | tr -dc 0-9)" -ge "$least" ] || fail "the system doesn't use the whole storage"
is_installed() { on '! test -e /usr/lib/homehub/programs'; }
wait_for 1500 "installed hub" is_installed
on ls /opt/private-home-hub/bin
nothing_has_failed
# The smart home runs next to the hub, and is started again when it ends. Linux only keeps the beginning of its name.
keeps_running() { on '[ "$(ps -C homehub-smart-h -o etimes= | tr -dc 0-9)" -gt 60 ]'; }
wait_for 300 "smart home that keeps running" keeps_running
on test -d /var/lib/private-home-hub/data/smart-home || fail "the smart home doesn't use the data of the hub"
# When there isn't enough memory, the hub goes first.
goes_first() { on '[ "$(cat "/proc/$(pgrep -o homehub-server)/oom_score_adj")" -gt "$(cat "/proc/$(pgrep -o homehub-smart-h)/oom_score_adj")" ]'; }
# Programs from an earlier run may not say so yet.
! on grep -q OOMScoreAdjust /etc/systemd/system/private-home-hub.service || goes_first || fail "the smart home could end before the hub when there isn't enough memory"
on 'free -m; uptime; ps -eo rss,times,comm --sort=-rss | awk "{ count[\$3]++; size[\$3] += \$1; time[\$3] += \$2 }
    END { for (name in size) if (size[name] > 20000) print int(size[name] / 1024) \" MB\", time[name] \" s\", count[name], name }" | sort -rn'
on resolvectl mdns | grep -q ': yes' || fail "nobody finds it as homehub.local"
on grep -q homehub: /run/issue.d/homehub.issue || fail "the screen doesn't show the link for the owner"
! on journalctl --no-pager | grep -q "homehub:[A-Za-z0-9]" || fail "the link for the owner is in the log"

link=$(on 'cat "$(find /var/lib /opt -name setup-link.txt | head -1)"' | sed 's|.*homehub://join/||' | tr -d '\r\n')
# The code has no padding, which basenc complains about after it has written everything.
(basenc --base64url -d <<< "$link" 2> /dev/null || true) | grep -qFe "$secret" || fail "the hub doesn't use the secret of the app"
on 'ls /media/setup; test -s /media/setup/installed.txt && ! test -e /media/setup/owner.txt' || fail "the card doesn't say that there is a hub on it"

key() { on cat /var/lib/private-home-hub/data/hub-key.txt; }
runs() { on systemctl is-active --quiet private-home-hub; }

if [ "$way" != card ]; then
    say "Starting without the card"
    ! mdir -b -i "$start" ::/EFI > /dev/null 2>&1 || fail "the card still starts"
    mdir -b -i "$work/card@@$(offset HOMEHUB)" ::/ | tee /dev/stderr | grep -q installed.txt \
        || fail "the card doesn't say that it has been used"
    ! mdir -b -i "$work/card@@$(offset HOMEHUB)" ::/ | grep -qE 'owner|own-storage' || fail "the secret is still on the card"
    hub=$(key)
    on poweroff || true
    wait "$computer" || true
    turn_on without the card
    wait_for 600 "sign-in without the card" on true
    wait_for 600 "the hub" runs
    [ "$(key)" = "$hub" ] || fail "it's another hub"
    nothing_has_failed
    say "All of it works"
    exit
fi

say "What the hub uses"
# As the hub asks for it, see disks.rs in hub-service.
on runuser -u homehub -- udisksctl mount --no-user-interaction -b /dev/disk/by-label/BACKUP || fail "the hub can't use a disk"
on runuser -u homehub -- udisksctl unmount --no-user-interaction -b /dev/disk/by-label/BACKUP
on 'timeout 300 runuser -u homehub -- env HOME=/tmp chromium --headless --disable-gpu --dump-dom \
    "data:text/html,<p>It%20works</p>" 2> /dev/null' | grep -q "It works" || fail "there is no browser for the assistant"

say "Another version of the hub, from another computer"
# The same programs again, because there are no others here. The hub tries them as if they were new.
on_hub() { on 'cat > /run/on-hub.sh' < "$here/../scripts/on-hub.sh" && on sh /run/on-hub.sh "$@"; }
tar --zstd -C "$programs" -cf - . | on 'cat > /var/cache/homehub-new.tar.zst'
on_hub update /var/cache/homehub-new.tar.zst || fail "the hub can't be replaced"
on_hub back || fail "the hub can't go back"
on_hub log-level info,hub_server=debug
on_hub status
on_hub log 20 | grep -q . || fail "there are no logs"
on 'ls /var/cache' | grep -q '^homehub-before$' || fail "the version before isn't there"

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

say "Moving from the card into the computer"
move_in="HOMEHUB_STORAGE=SD /usr/lib/homehub/move-in"
on "$move_in"
own=$(on "$move_in" | sed -n 's/^To do it: move-in --delete //p')
hub=$(key)
on "$forget_nothing"
on "$move_in --delete mmcblk9" && fail "it deletes a disk that isn't there"
# It may turn off before it has said so.
on "$move_in --delete ${own:?}" || true
since=$SECONDS
while kill -0 "$computer" 2> /dev/null; do
    [ $((SECONDS - since)) -lt 600 ] || fail "the computer doesn't turn off"
    sleep 2
done
turn_on without the card
wait_for 600 "sign-in without the card" on true
on 'findmnt /; df -h /; cat /etc/fstab; ls /media/setup'
[ "$(on df --output=size -BG / | tail -1 | tr -dc 0-9)" -ge 28 ] || fail "the system doesn't use the whole storage"
wait_for 600 "the hub" runs
[ "$(key)" = "$hub" ] || fail "it's another hub"
nothing_has_failed

say "All of it works"
