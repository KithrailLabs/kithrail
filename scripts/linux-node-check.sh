#!/bin/sh
# Test-only init process in a microvm with no network or host directories.
set -eu
umask 077
export PATH=/bin:/sbin
mount -t devtmpfs devtmpfs /dev
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mount -t tmpfs -o size=128m tmpfs /tmp
export TMPDIR=/tmp HOME=/tmp
export XDG_SESSION_ID=offlinecheck
export KITHRAIL_HOME=/tmp/node KITHRAIL_KEY_FILE=/tmp/device
# File limits can be set at a parent service slice. The helper has
# different cgroups for Firecracker. This controller governs only the daemon.
cg=/sys/fs/cgroup
mount -t cgroup2 cgroup2 "$cg"
echo +memory >"$cg/cgroup.subtree_control"
mkdir "$cg/team"
echo +memory >"$cg/team/cgroup.subtree_control"
mkdir "$cg/team/worker"
echo 402653184 >"$cg/team/worker/memory.max"
echo 268435456 >"$cg/team/memory.high"
start_service() {
    sh -ec 'echo $$ >/sys/fs/cgroup/team/worker/cgroup.procs; exec kithraild serve --offline' &
    service=$!
    for i in $(/bin/busybox seq 1 100); do
        if [ -S "$KITHRAIL_HOME/control.sock" ]; then return 0; fi
        sleep 0.2
    done
    exit 1
}
check_memory() {
    for attempt in $(seq 1 30); do
        kithraild status --project "$project" >/tmp/readings
        if grep -q "\"limit_mib\": $1," /tmp/readings &&
            grep -q "\"total_mib\": $1" /tmp/readings &&
            grep -q '"unavailable": false' /tmp/readings; then
            if grep -q '/sys/fs/cgroup/team' /tmp/readings; then exit 1; fi
            return 0
        fi
        sleep .25
    done
    grep -E 'memory_pressure|limit_mib|unavailable|total_mib|remaining_mib|free_mib' /tmp/readings
    exit 1
}
echo 'Checking read-only Linux preflight'
kithraild doctor --verify >/tmp/doctor
test ! -e "$KITHRAIL_HOME" && test ! -e "$KITHRAIL_KEY_FILE"
grep -q '"hypervisor": "Firecracker"' /tmp/doctor
grep -q '"host_present": false' /tmp/doctor
grep -q '"image_present": false' /tmp/doctor
grep -q '"host_limits": null' /tmp/doctor
echo 'Checking Linux host resource inventory'
# The isolated initramfs has no host mount or privileged VM service. Check
# only the group-readable inventory exposed by the installer.
/bin/busybox mkdir -p /var/lib/kithrail/image
inventory=/var/lib/kithrail/image/host-limits.json
echo '{"cores":3,"memory_mib":2048,"disk_mib":16384,"pids":256,"seconds":1800}' >"$inventory"
/bin/busybox chmod 0666 "$inventory"
kithraild doctor >/tmp/untrusted
grep -q '"host_limits": null' /tmp/untrusted
/bin/busybox chmod 0444 "$inventory"
kithraild doctor >/tmp/limited
grep -q '"host_limits": {' /tmp/limited
grep -q '"disk_mib": 16384' /tmp/limited
grep -q '"memory_mib": 2048' /tmp/limited
grep -q '"host_present": false' /tmp/limited
test ! -e "$KITHRAIL_HOME" && test ! -e "$KITHRAIL_KEY_FILE"
echo 'Checking Linux identity and storage'
kithraild init >/tmp/identity
start_service
kithraild create --name "Offline project" --vision "Linux migration" >/tmp/project
project=$(sed -n 's/^  "project": "\([a-f0-9]*\)".*/\1/p' /tmp/project)
test -n "$project"
echo 'Checking live v2 memory bounds in a nested service'
check_memory 256
test -f /tmp/session-probed
grep -q '"idle_secs": null' /tmp/readings
echo 'Kithrail reported memory without assuming a stalled session was idle'
echo max >"$cg/team/memory.high"
check_memory 384
echo 234881024 >"$cg/team/memory.high"
check_memory 224
kithraild objective "$project" "Verify a private railway schedule" >/dev/null
echo '{"op":"doctor"}' | kithraild request - >/tmp/quick
grep -q '"verify": false' /tmp/quick
kithraild stop >/dev/null
kithraild backup /tmp/archive >/dev/null
if grep -q 'railway schedule' /tmp/archive; then exit 1; fi
kithraild shutdown >/dev/null
wait "$service"
echo 'Restoring Linux node in a second profile'
export KITHRAIL_HOME=/tmp/restore
kithraild restore /tmp/archive >/dev/null
start_service
kithraild identity >/tmp/identity2
cmp /tmp/identity /tmp/identity2
check_memory 224
kithraild status --project "$project" >/tmp/state
grep -q 'Verify a private railway schedule' /tmp/state
grep -q '"enabled": false' /tmp/state
grep -q '"host_limits": {' /tmp/state
grep -q '"disk_mib": 16384' /tmp/state
kithraild shutdown >/dev/null
wait "$service"
echo 'Kithrail Linux node restored and verified'
exec /bin/busybox poweroff -f
