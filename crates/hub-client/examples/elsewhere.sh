#!/bin/bash
# A hub at home and a device somewhere else, both with the same addresses inside, each behind a router that lets nobody
# in, and a relay on a pretend internet between them. Nothing of it touches the network of this computer. Needs root,
# iproute2, iptables, openssl, `cargo install iroh-relay --features server`, and
# `cargo build -p hub-server -p hub-client --example elsewhere --bin homehub-server`.
#
#   elsewhere.sh <iroh-relay> <homehub-server> <elsewhere> [direct|relayed|moving] [delay in ms] [Mbit/s] [lost in %]
#
# With `relayed`, the routers choose another port for every destination, and there is no direct way. With `moving`, the
# device starts at home, leaves, and comes back. The delay is that of
# every packet, so a round trip takes twice as long. PostgreSQL does not run as root, so the hub runs as $HUB_USER.
set -e
here=$(dirname "$(realpath "$0")") relay=$(realpath "$1") server=$(realpath "$2") program=$(realpath "$3")
kind=${4:-direct} delay=${5:-20} rate=${6:-50} loss=${7:-0}
work=$(mktemp -d)
chmod 755 "$work"
cleanup() {
    kill $device 2>/dev/null || true
    kill -INT $hub 2>/dev/null && wait $hub 2>/dev/null || true
    kill $relay_process $internet 2>/dev/null || true
    for name in internet router-a router-b home-a home-b; do ip netns del $name 2>/dev/null || true; done
    echo "what everybody had to say is in $work"
}
trap cleanup EXIT
trap 'exit 1' INT TERM

for name in internet router-a router-b home-a home-b; do
    ip netns add $name
    ip -n $name link set lo up
done
python3 "$here/internet.py" $delay $rate $loss internet=203.0.113.10 router-a=203.0.113.1 router-b=203.0.113.2 \
    > "$work/internet.log" &
internet=$!
until grep -q there "$work/internet.log"; do sleep 0.1; done
random=$([ "$kind" = relayed ] && echo --random-fully || true)
for home in a b; do
    ip link add lan netns router-$home type veth peer name eth0 netns home-$home
    ip -n router-$home addr add 192.168.1.1/24 dev lan
    ip -n home-$home addr add 192.168.1.2/24 dev eth0
    ip -n router-$home link set lan up
    ip -n home-$home link set eth0 up
    ip -n home-$home route add default via 192.168.1.1
    ip netns exec router-$home sh -c 'echo 1 > /proc/sys/net/ipv4/ip_forward'
    ip netns exec router-$home iptables -t nat -A POSTROUTING -o wan -j MASQUERADE $random
    ip netns exec router-$home iptables -A FORWARD -i wan -m conntrack --ctstate ESTABLISHED,RELATED -j ACCEPT
    ip netns exec router-$home iptables -A FORWARD -i wan -j DROP
    # As routers do. An answer that nobody is there would also spoil the port for the way out.
    ip netns exec router-$home iptables -A INPUT -i wan -j DROP
done

cd "$work"
new_key="-newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes"
openssl req -x509 $new_key -days 2 -subj "/CN=pretend authority" -keyout ca.key -out ca.crt 2>/dev/null
openssl req $new_key -subj "/CN=relay" -keyout relay.key -out relay.csr 2>/dev/null
openssl x509 -req -in relay.csr -CA ca.crt -CAkey ca.key -days 2 -out relay.crt \
    -extfile <(printf 'subjectAltName=IP:203.0.113.10\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth') 2>/dev/null
cat > relay.toml <<END
enable_relay = true
enable_quic_addr_discovery = true
enable_metrics = false
http_bind_addr = "203.0.113.10:80"
[tls]
https_bind_addr = "203.0.113.10:443"
quic_bind_addr = "203.0.113.10:7842"
cert_mode = "Manual"
manual_cert_path = "$work/relay.crt"
manual_key_path = "$work/relay.key"
END
ip netns exec internet "$relay" --config-path relay.toml > relay.log 2>&1 &
relay_process=$!
mkdir shared data
if [ "$kind" = moving ]; then
    # Another network that the hub is in, and the device only while it is at home.
    ip link add eth1 netns home-a type veth peer name eth1 netns home-b
    ip -n home-a addr add 10.0.0.1/24 dev eth1
    ip -n home-b addr add 10.0.0.2/24 dev eth1
    ip -n home-a link set eth1 up
    ip -n home-b link set eth1 up
fi
[ -z "$HUB_USER" ] || chown $HUB_USER data
# Takes the place of the shell it is called in.
in_home() {
    local home=$1
    shift
    exec env -u HTTPS_PROXY -u https_proxy -u HTTP_PROXY -u http_proxy SSL_CERT_FILE="$work/ca.crt" HOMEHUB_DATA="$work/data" \
        ip netns exec home-$home "$@"
}
sleep 1
(in_home a ${HUB_USER:+setpriv --reuid $HUB_USER --regid $HUB_USER --init-groups} "$server" --unlisted --no-photo-search --no-photo-reading --no-transcription \
    --relay https://203.0.113.10) > hub.log 2>&1 &
hub=$!
until [ -s data/setup-link.txt ]; do
    kill -0 $hub 2>/dev/null || { tail -5 hub.log; exit 1; }
    sleep 0.2
done
sleep 1
run() {
    (in_home $1 "$program" $2 shared) &
    device=$!
}
run a home
wait $device || { tail -20 hub.log relay.log; exit 1; }
if [ "$kind" = moving ]; then
    run b moving
    for move in del add del add; do
        sleep 6
        echo "the network at home: $move"
        ip -n home-b addr $move 10.0.0.2/24 dev eth1
    done
    sleep 8
else
    run b away
    wait $device || { tail -20 hub.log relay.log; exit 1; }
fi
