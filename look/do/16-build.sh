cp look/before/windows.rs crates/hub-ui/src/taskbar_field/; cp look/before/taskbar_field.rs crates/hub-ui/src/; cp look/before/Cargo.toml crates/hub-ui/
cargo build -p hub-desktop -p hub-test-home --bin homehub > "$RUNNER_TEMP/build.log" 2>&1; echo "built: $?"; tail -c 700 "$RUNNER_TEMP/build.log"
