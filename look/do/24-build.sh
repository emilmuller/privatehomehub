# Builds the questions of the assistant as a part of its own.
cargo build --locked -p hub-desktop -p hub-test-home 2>&1 | tail -c 6000
git rev-parse HEAD > target/look-commit
