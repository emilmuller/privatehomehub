#!/bin/bash
# Builds the program for the system in GOOS and GOARCH, or for this one: ./build.sh <file>
# Tests what goes into it: ./build.sh --test
set -eo pipefail
into="$(realpath -m -- "$1")"
cd "$(dirname "$0")"
if [ "$1" = --test ]; then
  # With all of Tailscale, because the pretend one of the test needs more of it.
  go vet ./...
  exec go test ./...
fi
# What the hub needs of Tailscale. The rest is not even in the program, such as sending logs, SSH, or letting whoever
# manages the network change this device.
needs=acme,bakedroots,c2n,dns,dnsresolvecache,gro,health,ipnbus,nattraversal,peerapiserver,portmapper,serve,udptransport,useproxy
tags="$(GOOS='' GOARCH='' go run tailscale.com/cmd/featuretags --min --tsnet --add="$needs")"
mkdir -p "$(dirname "$into")"
CGO_ENABLED=0 go build -trimpath -ldflags '-s -w' -tags "$tags" -o "$into" .
