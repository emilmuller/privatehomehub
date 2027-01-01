# U-Boot of the Home Assistant Green runs this once in place of the start script of Home Assistant OS, see
# start-from-stick. It never looks for a stick by itself as long as there is something to start in the Green.
#
# If the stick doesn't start, Home Assistant does. If the stick hangs, that happens when somebody turns the Green off and
# on, because the file that asks for the stick is gone by then.
setenv ha_type ${devtype}
setenv ha_disk ${devnum}
setenv ha_part ${distro_bootpart}
if test -e ${ha_type} ${ha_disk}:${ha_part} homehub-once; then
    fatrm ${ha_type} ${ha_disk}:${ha_part} homehub-once
    setenv ha_runs boot.scr
    if test -e ${ha_type} ${ha_disk}:${ha_part} homehub-direct; then
        fatrm ${ha_type} ${ha_disk}:${ha_part} homehub-direct
        setenv ha_runs from-home-assistant/direct.scr
    fi
    usb start
    # Some sticks only answer the second time. START is always the second part.
    for stick in 0 1 2 3 again 0 1 2 3; do
        if test ${stick} = again; then
            usb reset
        elif load usb ${stick}:2 ${scriptaddr} ${ha_runs}; then
            setenv devtype usb
            setenv devnum ${stick}
            setenv distro_bootpart 2
            source ${scriptaddr}
        fi
    done
fi
setenv devtype ${ha_type}
setenv devnum ${ha_disk}
setenv distro_bootpart ${ha_part}
if load ${devtype} ${devnum}:${distro_bootpart} ${scriptaddr} boot-ha.scr; then
    source ${scriptaddr}
fi
