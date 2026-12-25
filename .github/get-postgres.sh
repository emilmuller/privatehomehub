#!/bin/bash
# Downloads the PostgreSQL of the hub once for a whole job. Otherwise every hub gets its own, until the website refuses.
# It is the same one as in crates/hub-postgres/src/install.rs.
set -eo pipefail

case "$RUNNER_OS-$RUNNER_ARCH" in
  Windows-X64) platform=windows-amd64 ;;
  Linux-X64) platform=linux-amd64 ;;
  Linux-ARM64) platform=linux-arm64v8 ;;
  *) echo "There is no PostgreSQL for $RUNNER_OS on $RUNNER_ARCH" && exit 1 ;;
esac
source=crates/hub-postgres/src/install.rs
version="$(sed -n 's/.*const VERSION: &str = "\(.*\)";/\1/p' "$source")"
fingerprint="$(sed -n "s/.*(\"$platform\", \"\([0-9a-f]*\)\").*/\1/p" "$source")"
name="embedded-postgres-binaries-$platform"
folder="$(cygpath -u "$RUNNER_TEMP" 2> /dev/null || echo "$RUNNER_TEMP")/postgres"
mkdir -p "$folder"
for site in https://maven-central.storage-download.googleapis.com/maven2 https://repo1.maven.org/maven2; do
  curl -fsSL --retry 3 "$site/io/zonky/test/postgres/$name/$version/$name-$version.jar" -o postgres.jar && break
done
echo "$fingerprint  postgres.jar" | sha256sum -c
7z e -so postgres.jar '*.txz' | xz -d | tar -x -C "$folder"
rm postgres.jar
ls "$folder/bin"
echo "HOMEHUB_POSTGRES_PROGRAMS=$(cygpath -w "$folder" 2> /dev/null || echo "$folder")" >> "$GITHUB_ENV"
