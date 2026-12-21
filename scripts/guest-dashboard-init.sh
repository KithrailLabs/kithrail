#!/bin/sh
# Test-only overlay. Never used to run agent-controlled tasks.
set -eu
export PATH=/bin:/sbin
echo "Mounting test desktop libraries"
mount -t devtmpfs devtmpfs /dev
mount -t proc proc /proc
mount -t sysfs sysfs /sys
# LOAD_MODULES
i=0
while [ ! -b /dev/vdb ] && [ "$i" -lt 100 ]; do sleep 0.05; i=$((i+1)); done
mount -t ext4 -o ro,nodev,nosuid,noload /dev/vdb /opt/tools
mount -o bind /opt/tools/usr /usr
ln -s /usr/lib/x86_64-linux-gnu /lib/x86_64-linux-gnu
ln -s /usr/lib64 /lib64
mkdir -p /tmp /dev/shm /run /var /work/.home/tmp /var/lib/dbus /var/cache /dev/pts
mount -t devpts devpts /dev/pts
mount -t tmpfs -o size=256m,nodev,nosuid tmpfs /dev/shm
mount -t tmpfs -o size=512m,nodev,nosuid tmpfs /tmp
mkdir -p /tmp/.X11-unix /tmp/.XIM-unix
chmod 1777 /tmp /tmp/.X11-unix /tmp/.XIM-unix /dev/shm
for dir in fonts dbus-1 glvnd gtk-3.0; do
    if [ -d "/opt/tools/etc/$dir" ]; then ln -s "/opt/tools/etc/$dir" "/etc/$dir"; fi
done
echo '127.0.0.1 localhost' >/etc/hosts
tr -d '-' </proc/sys/kernel/random/uuid >/etc/machine-id
ln -s /etc/machine-id /var/lib/dbus/machine-id
if [ -f /test-no-indicator ]; then
    for lib in /usr/lib/x86_64-linux-gnu/lib*appindicator3.so.1.*; do
        if [ -f "$lib" ]; then mount -o bind /dev/null "$lib"; fi
    done
fi
chown -R 1000:1000 /work
chmod 0700 /work/.home /work/.home/tmp
exec /sbin/test-runner
