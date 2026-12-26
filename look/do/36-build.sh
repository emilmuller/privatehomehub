# Builds the app without add-ons.
set -o pipefail
cargo build --locked -p hub-desktop -p hub-test-home 2>&1 | tail -c 6000 || exit 1
git rev-parse HEAD > target/look-commit
