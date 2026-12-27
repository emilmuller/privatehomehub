#!/bin/sh
# Writes down all migrations, right before a version becomes public. From then on, the hub doesn't build if one of them
# was changed, because homes that people have already ran it.
set -eu
cd "$(dirname "$0")/.."
find crates -type f -name '[0-9]*.sql' | LC_ALL=C sort | xargs sha256sum > crates/hub-server/released-migrations.txt
wc -l crates/hub-server/released-migrations.txt
