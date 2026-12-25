#!/bin/sh
# Checks on Linux or a Mac whether something compiles for Windows, without a compiler or libraries from there:
# scripts/check-windows.sh -p hub-desktop
#
# Some crates bring code in C. Nothing is linked for a check, so what stands in for that compiler only makes empty files.
set -e
cd "$(dirname "$0")/.."
target=x86_64-pc-windows-msvc
# A folder of its own, so that it does not wait for another cargo or throw away what that one has built.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/check-windows"
fake="$PWD/$CARGO_TARGET_DIR/fake"
case "$CARGO_TARGET_DIR" in /*) fake="$CARGO_TARGET_DIR/fake" ;; esac
mkdir -p "$fake"
cat > "$fake/cl" <<'END'
#!/bin/sh
for a in "$@"; do case "$a" in -Fo* | /Fo*) : > "${a#?Fo}" ;; esac; done
before=
for a in "$@"; do [ "$before" = -o ] && : > "$a"; before="$a"; done
exit 0
END
cat > "$fake/lib" <<'END'
#!/bin/sh
for a in "$@"; do case "$a" in -out:* | /out:* | -OUT:* | /OUT:*) : > "${a#?????}" ;; esac; done
exit 0
END
chmod +x "$fake/cl" "$fake/lib"
export CC_x86_64_pc_windows_msvc="$fake/cl" CXX_x86_64_pc_windows_msvc="$fake/cl" AR_x86_64_pc_windows_msvc="$fake/lib"
rustup target add "$target" > /dev/null 2>&1 || true
exec cargo check --target "$target" "$@"
