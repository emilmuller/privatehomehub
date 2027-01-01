#!/bin/sh
# What scripts/on-hub.ps1 does on a hub with Linux, as its administrator. It works on every computer where
# `homehub-server install` has made the hub a service, not only on those that started from a card.
#
# It keeps the version that ran before the last change, so that there is a way back also when the new version works and
# somebody doesn't like it. The data stays as it is then. If the older version can't use it, the hub goes on as it was.
set -eu
programs=/opt/private-home-hub/bin
before=/var/cache/homehub-before
settings=/etc/systemd/system/private-home-hub.service.d/log.conf
unit=private-home-hub

new='' now=''
trap 'rm -rf "$new" "$now"' EXIT

say() { printf '%s\n' "$*"; }
version_in() { "$1/homehub-server" --version | awk '{ print $NF }'; }
data() { cat "$programs/data-folder.txt" 2> /dev/null || echo /var/lib/private-home-hub/data; }

# Installs the hub in a folder over the one that is there, which checks itself whether it works.
replace_with() {
    now=$(mktemp -d /var/cache/homehub-now.XXXXXX)
    chmod 755 "$now"
    find "$programs" -maxdepth 1 -type f -name 'homehub-*' -exec cp -p {} "$now" \;
    say "Replacing $(version_in "$now") with $(version_in "$1")"
    # Until the hub has an owner, this also says the link that makes somebody the owner. It belongs to nobody who reads
    # along here, or in what a script has written down.
    { "$1/homehub-server" install && touch "$now/it-works"; } | sed -u '/homehub:/d'
    rm "$now/it-works" 2> /dev/null || exit 1
    rm -rf "$before"
    mv "$now" "$before"
    say "The hub runs $(version_in "$programs"). To go back to $(version_in "$before"), use 'back'."
}

case "${1:-}" in
update)
    new=$(mktemp -d /var/cache/homehub-new.XXXXXX)
    chmod 755 "$new"
    tar --zstd -C "$new" -xf "$2"
    rm -f "$2"
    replace_with "$new"
    ;;
back)
    [ -d "$before" ] || { say "There is no version to go back to on this hub" >&2; exit 1; }
    replace_with "$before"
    ;;
log)
    # The newest file of the hub, and that of the smart home.
    set -- "${2:-200}" "${3:-}"
    folder=$(data)/logs
    files=
    for kind in hub. smart-home.; do
        file=$(find "$folder" -maxdepth 1 -type f -name "$kind*" -printf '%T@ %p\n' | sort -n | tail -1 | cut -d' ' -f2-)
        files="$files $file"
    done
    # shellcheck disable=SC2086
    exec tail -n "$1" ${2:+-F} $files
    ;;
log-level)
    if [ "${2:-usual}" = usual ]; then
        rm -f "$settings"
    else
        mkdir -p "$(dirname "$settings")"
        printf '[Service]\nEnvironment="HOMEHUB_LOG=%s"\n' "$2" > "$settings"
    fi
    systemctl daemon-reload
    systemctl restart "$unit"
    ;;
restart)
    systemctl restart "$unit"
    ;;
status)
    say "Version   $(version_in "$programs")$([ -d "$before" ] && printf ', before that %s' "$(version_in "$before")")"
    say "Hub       $(systemctl is-active "$unit") since $(systemctl show -P ActiveEnterTimestamp "$unit")"
    say "Computer  $(tr -d '\0' < /proc/device-tree/model 2> /dev/null || uname -m), Linux $(uname -r), on $(uptime -p | sed 's/^up //')"
    say "Work      $(cut -d' ' -f1-3 /proc/loadavg) on $(nproc) processors"
    for zone in /sys/class/thermal/thermal_zone*; do
        if [ -r "$zone/temp" ]; then say "Heat      $(($(cat "$zone/temp") / 1000)) °C $(cat "$zone/type")"; fi
    done
    say "Clock     $(timedatectl show -P NTPSynchronized | sed 's/yes/set by the internet/; s/no/not set by the internet/')"
    say "Antenna   $(find /dev/serial/by-id -type l -printf '%f ' 2> /dev/null | grep . || echo none)"
    free -h | sed -n '1p;2p'
    df -h / "$(data)" | sort -u
    ps -eo rss,pcpu,args --sort=-rss | awk 'NR > 1 && NR < 9 { printf "%5d MB %5s %%  %s\n", $1 / 1024, $2, $3 }'
    systemctl --failed --no-legend --no-pager
    ;;
*)
    say "Usage: on-hub.sh update <package> | back | log [lines] [follow] | log-level <filter or usual> | restart | status" >&2
    exit 2
    ;;
esac
