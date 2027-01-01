# Starts Linux from the stick without our U-Boot and systemd-boot, in case they don't get along with this computer. It is
# for somebody who wants to find out why: nothing gets installed or deleted, and whoever has put a key on the stick can
# sign in. It only knows the Linux that came with the stick. See start-from-stick.
setenv homehub_on "${devtype} ${devnum}:${distro_bootpart}"
if load ${homehub_on} ${kernel_addr_r} @LINUX@ && load ${homehub_on} ${ramdisk_addr_r} @INITRD@; then
    setenv homehub_initrd ${ramdisk_addr_r}:${filesize}
    setenv homehub_tree ${fdtcontroladdr}
    if load ${homehub_on} ${fdt_addr_r} @DEVICE_TREE@; then
        setenv homehub_tree ${fdt_addr_r}
    fi
    setenv bootargs "@OPTIONS@ homehub.stay"
    booti ${kernel_addr_r} ${homehub_initrd} ${homehub_tree}
fi
