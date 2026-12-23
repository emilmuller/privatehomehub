#!/bin/bash
# Two homes with the same addresses inside, each behind a router of its own that lets nobody in, and a relay on a pretend
# internet between them. Nothing of it touches the network of this computer. Needs root, iproute2, iptables, openssl and
# https://github.com/n0-computer/iroh/releases (iroh-relay), and `cargo build -p hub-bridge --example far_apart`.
#
#   far-apart.sh <iroh-relay> <far_apart> [direct|relayed]
#
# With `relayed`, the routers choose another port for every destination, and there is no direct way.
set -e
relay=$(realpath "$1") program=$(realpath "$2") kind=${3:-direct}
work=$(mktemp -d)
cleanup() {
    kill $relay_process $other 2>/dev/null || true
    for name in internet router-a router-b home-a home-b; do ip netns del $name 2>/dev/null || true; done
    rm -rf "$work"
}
trap cleanup EXIT

ip netns add internet
ip -n internet link set lo up
ip -n internet link add net type bridge
ip -n internet addr add 203.0.113.10/24 dev net
ip -n internet link set net up
random=$([ "$kind" = relayed ] && echo --random-fully || true)
number=1
for home in a b; do
    ip netns add router-$home
    ip netns add home-$home
    ip link add wan netns router-$home type veth peer name to-$home netns internet
    ip link add lan netns router-$home type veth peer name eth0 netns home-$home
    ip -n internet link set to-$home master net up
    ip -n router-$home addr add 203.0.113.$number/24 dev wan
    ip -n router-$home addr add 192.168.1.1/24 dev lan
    ip -n home-$home addr add 192.168.1.2/24 dev eth0
    for device in lo wan lan; do ip -n router-$home link set $device up; done
    ip -n home-$home link set lo up
    ip -n home-$home link set eth0 up
    ip -n home-$home route add default via 192.168.1.1
    ip netns exec router-$home sh -c 'echo 1 > /proc/sys/net/ipv4/ip_forward'
    ip netns exec router-$home iptables -t nat -A POSTROUTING -o wan -j MASQUERADE $random
    ip netns exec router-$home iptables -A FORWARD -i wan -m conntrack --ctstate ESTABLISHED,RELATED -j ACCEPT
    ip netns exec router-$home iptables -A FORWARD -i wan -j DROP
    # As routers do. An answer that nobody is there would also spoil the port for the way out.
    ip netns exec router-$home iptables -A INPUT -i wan -j DROP
    number=$((number + 1))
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
sleep 1
run() {
    env -u HTTPS_PROXY -u https_proxy -u HTTP_PROXY -u http_proxy SSL_CERT_FILE="$work/ca.crt" \
        ip netns exec home-$1 "$program" $1 "$work" https://203.0.113.10
}
run b &
other=$!
run a || cat relay.log
wait $other
