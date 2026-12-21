#!/bin/sh
# Trusted node integration fixture. No task code, host directories or NIC.
set -eu
umask 077
export PATH=/bin:/sbin TMPDIR=/tmp HOME=/tmp
export KITHRAIL_HOME=/tmp/node KITHRAIL_KEY_FILE=/tmp/device
mount -t devtmpfs devtmpfs /dev
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mount -t tmpfs -o size=192m,mode=0700,uid=1000,gid=1000 tmpfs /tmp
[ "$(ls -1 /sys/class/net)" = lo ]
/bin/busybox ip link set dev lo up
i=0
while [ "$i" -lt 300 ]; do
    for device in /dev/vport*p1; do
        if [ -c "$device" ]; then
            /sbin/peer-bridge
            exec /bin/busybox poweroff -f
        fi
    done
    sleep 0.1
    i=$((i+1))
done
echo 'Peer console did not start'
exit 1
