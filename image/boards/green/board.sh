# What is special about the Home Assistant Green, a small computer with a Rockchip RK3566. `build.sh` reads this file.
#
# Linux doesn't know this board by itself. Nabu Casa, who make it, publish what describes it with Home Assistant OS, for
# U-Boot and for Linux. Both are taken from there at one commit, so that nothing changes without somebody looking at it.
# A commit is also a checksum of everything in it.

home_assistant_os=22fca76ee364ea7d7247bb278e79a06c1f50c85e
u_boot=v2026.04
# The program that gets the memory going, and the one that stays below Linux. Rockchip allows everybody to pass them on.
rkbin=b4558da0860ca48bf1a571dd33ccba580b9abe23
memory=bin/rk35/rk3566_ddr_1056MHz_v1.18.bin
firmware=bin/rk35/rk3568_bl31_v1.43.elf

device_tree=rockchip/rk3566-ha-green.dtb
# What regulates the power of the card, the storage and USB, and the network, see drivers.py.
drivers=(rk808-regulator clk-rk808 realtek)
# The serial port inside, and the screen.
consoles="console=ttyS2,1500000n8 console=tty0"

build_packages=(bc bison device-tree-compiler flex gcc libc6-dev libgnutls28-dev libssl-dev linux-source-6.12 make
    python3-dev python3-pyelftools python3-setuptools swig uuid-dev)

# Gets some folders of a repository as they were at one commit.
get() { # <repository> <commit or tag> <folder> <path>...
    git init -q "$3"
    git -C "$3" config core.sparseCheckout true
    printf '%s\n' "${@:4}" > "$3/.git/info/sparse-checkout"
    git -C "$3" fetch -q --depth 1 --filter=blob:none "https://github.com/$1" "$2"
    git -C "$3" checkout -q FETCH_HEAD
}

get_sources() {
    get home-assistant/operating-system "$home_assistant_os" "$work/ha" /buildroot-external/board/nabucasa/green/
    patches="$work/ha/buildroot-external/board/nabucasa/green/patches"
}

# Makes the two parts that the chip reads from fixed places, before there are any partitions. With the patches, the first
# one looks for the second on a card before it takes the one in the Green, as in what Nabu Casa ships. So a card always
# starts, also one with something else on it, after the hub has moved into the Green.
boot_loader() { # <folder for the result>
    get rockchip-linux/rkbin "$rkbin" "$work/rkbin" "/$memory" "/$firmware"
    git clone -q --depth 1 --branch "$u_boot" https://github.com/u-boot/u-boot "$work/u-boot"
    (
        cd "$work/u-boot"
        for one in "$patches"/uboot/*.patch; do patch -s -p1 < "$one"; done
        export BL31="$work/rkbin/$firmware" ROCKCHIP_TPL="$work/rkbin/$memory"
        make -s green_defconfig
        add_settings "$here/boards/green/u-boot.config"
        make -s -j"$(nproc)"
    )
    # `partitions/10-boot-loader.conf` begins at 1 MiB, and this file belongs at 32 KiB.
    head -c $((1024 * 1024 - 32 * 1024)) "$work/u-boot/u-boot-rockchip.bin" > "$1/first"
    tail -c +$((1024 * 1024 - 32 * 1024 + 1)) "$work/u-boot/u-boot-rockchip.bin" > "$1/second"
    # A partition has whole sectors.
    truncate -s %512 "$1/second"
    first_at=$((32 * 1024))

    # The same once more for the U-Boot that Nabu Casa ships, see start.cmd. It is for 8 MiB, so the header is at 6 MiB.
    grep -qx CONFIG_TEXT_BASE=0x00800000 "$work/u-boot/.config"
    "$here/as-linux.py" "$work/u-boot/u-boot.bin" "$1/start/u-boot.img"
    sed 's/@PLACE@/0x600000/' "$here/start.cmd" > "$work/start.cmd"
    pack_script "$work/start.cmd" "$1/start/boot.scr"
    mkdir "$1/start/from-home-assistant"
    pack_script "$here/from-home-assistant/once.cmd" "$1/start/from-home-assistant/once.scr"
    cp "$here/from-home-assistant/start-from-stick" "$1/start/from-home-assistant/"
}

# For a look at what is wrong when a Green with Home Assistant OS doesn't get along with our U-Boot, see direct.cmd.
make_direct_start() { # <folder with what is in START>
    local entry file="$work/direct.cmd"
    entry=$(ls "$1"/loader/entries/*.conf)
    of_entry() { sed -n "s/^$1  *//p" "$entry"; }
    sed "s|@LINUX@|$(of_entry linux)|; s|@INITRD@|$(of_entry initrd)|; s|@DEVICE_TREE@|$(of_entry devicetree)|
        s|@OPTIONS@|$(of_entry options)|" "$here/from-home-assistant/direct.cmd" > "$file"
    ! grep '@[A-Z_]*@' "$file"
    pack_script "$file" "$1/from-home-assistant/direct.scr"
}

# Packs a script for U-Boot.
pack_script() { # <script> <file for the result>
    "$work/u-boot/tools/mkimage" -q -A arm64 -T script -C none -d "$1" "$2" > /dev/null
}

# Describes the board to Linux.
make_device_tree() { # <file for the result>
    local linux="$work/linux"
    mkdir "$linux"
    tar -C "$linux" --strip-components=1 -xf /usr/src/linux-source-6.12.tar.xz --wildcards \
        '*/arch/arm64/boot/dts/rockchip/*.dtsi' '*/include/dt-bindings'
    for one in "$patches"/linux/*.patch; do
        git -C "$linux" apply --include='*/rk3566-ha-green.dts' "$one" 2>> "$work/patches.log" || true
    done
    local board="$linux/arch/arm64/boot/dts/rockchip/rk3566-ha-green.dts"
    # The fastest way to talk to a card needs 1.8 V. The card then stays at it over a restart, and the chip, which begins
    # with 3.3 V, can't read it any more.
    printf '\n&sdmmc0 {\n\t/delete-property/ sd-uhs-sdr104;\n};\n' >> "$board"
    cpp -nostdinc -undef -D__DTS__ -x assembler-with-cpp -I "$linux/include" "$board" \
        | dtc -q -I dts -O dtb -i "$(dirname "$board")" -o "$1" -
    fdtget "$1" / model
}
