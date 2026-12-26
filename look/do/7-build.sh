set -x
date
cargo build --locked -p hub-wallpaper --example show 2>&1 | tail -40
date
ls -la target/debug/examples/*.exe
