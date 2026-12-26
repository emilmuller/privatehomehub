export RUSTC_BOOTSTRAP=1
export CARGO_TARGET_DIR=$TRIAL/target
export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS='--cfg getrandom_backend="wasm_js"'
export CC_wasm32_unknown_unknown=clang AR_wasm32_unknown_unknown=llvm-ar
