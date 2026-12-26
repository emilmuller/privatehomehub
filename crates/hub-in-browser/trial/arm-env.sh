R=/opt/arm64/root
export PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_SYSROOT_DIR=$R PKG_CONFIG_LIBDIR=$R/usr/lib/aarch64-linux-gnu/pkgconfig:$R/usr/share/pkgconfig
export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc CXX_aarch64_unknown_linux_gnu=aarch64-linux-gnu-g++ AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-L native=$R/usr/lib/aarch64-linux-gnu -C link-arg=-Wl,-rpath-link,$R/usr/lib/aarch64-linux-gnu"
export CFLAGS_aarch64_unknown_linux_gnu="-idirafter $R/usr/include -idirafter $R/usr/include/aarch64-linux-gnu"
export CXXFLAGS_aarch64_unknown_linux_gnu="$CFLAGS_aarch64_unknown_linux_gnu"
export BINDGEN_EXTRA_CLANG_ARGS_aarch64_unknown_linux_gnu="--sysroot=$R -I$R/usr/include -I$R/usr/include/aarch64-linux-gnu"
export CARGO_PROFILE_PREVIEW_DEBUG=false CARGO_PROFILE_PREVIEW_STRIP=symbols CARGO_PROFILE_PREVIEW_INCREMENTAL=false
export CARGO_TARGET_DIR=$TRIAL/target
