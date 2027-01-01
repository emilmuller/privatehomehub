# For a U-Boot that isn't ours, such as the one that came with the computer. It doesn't know how to start systemd-boot,
# but it starts Linux, and our U-Boot looks like Linux to it. So nothing has to be replaced that the computer needs to
# start at all.
if load ${devtype} ${devnum}:${distro_bootpart} @PLACE@ u-boot.img; then
    booti @PLACE@ - ${fdtcontroladdr}
fi
