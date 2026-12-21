#!/bin/sh
set -eu
export PATH=/bin:/sbin
mount -t devtmpfs devtmpfs /dev
mount -t proc proc /proc
# Bash opens process substitutions through the calling guest's file descriptors.
ln -s /proc/self/fd /dev/fd
ln -s /proc/self/fd/0 /dev/stdin
ln -s /proc/self/fd/1 /dev/stdout
ln -s /proc/self/fd/2 /dev/stderr
mount -t sysfs sysfs /sys
# LOAD_MODULES
# Some test suites start an in-process TCP server. Require that the VM
# has only its private loopback interface before enabling localhost.
[ "$(ls -1 /sys/class/net)" = lo ] || exit 1
/bin/busybox ip link set dev lo up
printf '%s\n' '127.0.0.1 localhost' '::1 localhost' > /etc/hosts
i=0
while [ ! -b /dev/vda ] && [ "$i" -lt 60 ]; do
    sleep 0.05
    i=$((i+1))
done
[ -b /dev/vda ] || exit 1
/sbin/mke2fs -q -F -t ext4 -m 0 -E nodiscard /dev/vda
rm /sbin/mke2fs
# The optional read-only source view is created entirely inside this guest.
# Only the merged tree is traversable by the unprivileged task UID.
root=/work
case " $(cat /proc/cmdline) " in
  *" kithrail.layer=1 "*)
    mkdir -p /run/private/drive /run/private/inputs
    chmod 0700 /run/private
    mount -t ext4 -o nodev,nosuid /dev/vda /run/private/drive
    root=/run/private/drive/upper
    mkdir "$root" /run/private/drive/overlay
    ;;
  *) mount -t ext4 -o nodev,nosuid /dev/vda /work ;;
esac
chown 1000:1000 "$root"
if [ -b /dev/vdb ]; then
    mount -t ext4 -o ro,nodev,nosuid,noload /dev/vdb /opt/tools
    if [ -f /opt/tools/bin/rust-lld ] && [ -f /opt/tools/lib/libgcc_s.so.1 ]; then
        ln -s /opt/tools/lib/libgcc_s.so.1 /usr/lib/libgcc_s.so
        ln -s "/lib/ld-musl-$(uname -m).so.1" /usr/lib/libc.so
    fi
    # Git clients can deliberately clear their environment and use the
    # standard absolute path. Keep their binary and libraries on the
    # read-only tools volume even when LD_LIBRARY_PATH is absent.
    if [ -x /opt/tools/bin/git ]; then
        # Git invokes these built-ins by their dashed names even for a
        # local clone between two directories on the private guest disk.
        for entry in git git-upload-pack git-receive-pack; do
            ln -s /opt/tools/bin/git "/usr/bin/$entry"
        done
        printf '%s\n' /lib /opt/tools/lib /opt/tools/lib64 /usr/lib >"/etc/ld-musl-$(uname -m).path"
    fi
    # Keep musl and GNU search paths independent. In particular a GNU
    # extension must load the same libc as the standard Godot executable.
    if [ -d /opt/tools/gnu/usr/lib ]; then
        arch="$(uname -m)"
        triplet="$arch-linux-gnu"
        gnu=/opt/tools/gnu/usr
        libraries="$gnu/lib/$triplet"
        [ -f "$libraries/libc.so.6" ]
        ln -s "$libraries" "/lib/$triplet"
        ln -s "$libraries" "/usr/lib/$triplet"
        case "$arch" in
            aarch64) ln -s "$libraries/ld-linux-aarch64.so.1" /lib/ld-linux-aarch64.so.1 ;;
            x86_64)
                mkdir -p /lib64
                ln -s "$libraries/ld-linux-x86-64.so.2" /lib64/ld-linux-x86-64.so.2
                ln -s "$gnu/include" /usr/include
                ln -s "$gnu/lib/gcc" /usr/lib/gcc
                ln -s "$gnu/libexec" /usr/libexec
                ;;
            *) exit 1 ;;
        esac
        printf '%s\n' /lib /opt/tools/lib /opt/tools/lib64 /usr/lib >"/etc/ld-musl-$arch.path"
        mkdir -p /usr/share /dev/shm
        if [ -d "$gnu/share/glvnd" ]; then ln -s "$gnu/share/glvnd" /usr/share/glvnd; fi
        ln -s /opt/tools/gnu/fonts.conf /etc/fonts.conf
        mount -t tmpfs -o size=64m,mode=1777,nodev,nosuid,noexec tmpfs /dev/shm
        printf '%s\n' 'guest:x:1000:1000:Guest:/work/.home:/bin/sh' >/etc/passwd
        printf '%s\n' 'guest:x:1000:' >/etc/group
    fi
    if [ -x /opt/tools/bin/Xvfb ]; then
        mkdir -p /usr/share
        ln -s /opt/tools/share/X11 /usr/share/X11
        ln -s /opt/tools/bin/xkbcomp /usr/bin/xkbcomp
    fi
    if [ -f /opt/tools/bin/bash ]; then ln -s /opt/tools/bin/bash /bin/bash; fi
    if [ -f /opt/tools/bin/python3 ]; then ln -s /opt/tools/bin/python3 /usr/bin/python3; fi
fi
ln -s /bin/env /usr/bin/env
mkdir -p "$root/.home/tmp" "$root/.home/cargo"
if [ -f /opt/tools/cargo/config.toml ]; then cp /opt/tools/cargo/config.toml "$root/.home/cargo/config.toml"; fi
chown -R 1000:1000 "$root/.home"
mount -o bind "$root/.home/tmp" /tmp
mkdir -p /tmp/.X11-unix /tmp/.XIM-unix
chmod 1777 /tmp/.X11-unix /tmp/.XIM-unix
chmod 0700 /tmp
exec /sbin/kithrail-guest
