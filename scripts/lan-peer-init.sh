#!/bin/sh
# Test-only Linux node. No project work or development tools run here.
set -eu
export PATH=/bin:/sbin
umask 077
mount -t devtmpfs devtmpfs /dev
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mount -t tmpfs -o size=192m,mode=0700,uid=1000,gid=1000 tmpfs /tmp
# LOAD_DRIVERS
address=$(sed -n 's/^.* peer=\([0-9]*\) .*$/\1/p' /proc/cmdline)
epoch=$(sed -n 's/^.* epoch=\([0-9]*\).*$/\1/p' /proc/cmdline)
case "$address" in 21|22|23) ;; *) exit 1 ;; esac
/bin/busybox date -u -s "@$epoch"
ip link set lo up
ip link set eth0 up
ip addr add "10.54.38.$address/24" dev eth0
[ -z "$(ip route show default | /bin/busybox grep '^default' || :)" ]
i=0
while [ "$i" -lt 300 ]; do
    for device in /dev/vport*p1; do
        if [ -c "$device" ]; then
            /sbin/lan-peer
            exec poweroff -f
        fi
    done
    sleep 0.1
    i=$((i+1))
done
exit 1
