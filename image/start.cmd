# For a U-Boot that isn't ours, such as the one that came with the computer. It doesn't know how to start systemd-boot,
# but it starts Linux, and our U-Boot looks like Linux to it. So nothing has to be replaced that the computer needs to
# start at all.
#
# A disk can take too long to answer once, and then it doesn't answer at all until it has been started again. Nobody is
# there to turn the computer off and on, so this does it.
for turn in 1 2 3 4 5; do
    if load ${devtype} ${devnum}:${distro_bootpart} @PLACE@ u-boot.img; then
        booti @PLACE@ - ${fdtcontroladdr}
    fi
    sleep 2
    if test ${devtype} = usb; then
        usb reset
    else
        mmc dev ${devnum}
        mmc rescan
    fi
done
