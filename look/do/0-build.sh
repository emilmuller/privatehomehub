# Builds what came since the first build began.
cargo build --locked -p hub-desktop -p hub-test-home 2>&1 | tail -c 6000; git rev-parse HEAD > target/look-commit; git log --oneline -1
