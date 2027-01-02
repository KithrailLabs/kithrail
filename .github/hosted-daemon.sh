#!/usr/bin/env bash
# Test the daemon and helpers produced by this job. Never stage a profile,
# model weights or an account. A hosted trial does not certify a release.
set -euo pipefail
umask 077
ulimit -c 0
if [[ ${GITHUB_ACTIONS:-} != true || ${RUNNER_ENVIRONMENT:-} != github-hosted ||
      ${GITHUB_REPOSITORY:-} != KithrailLabs/kithrail || ${GITHUB_EVENT_NAME:-} != push ||
      ${RUNNER_OS:-} != Linux || ${RUNNER_ARCH:-} != X64 ||
      ( ${GITHUB_REF:-} != refs/heads/ci/native-builds && ${GITHUB_REF:-} != refs/heads/main ) ||
      ( ${1:-} != save && ${1:-} != verify ) || $# != 1 ]]; then
    echo 'Only for disposable hosted Linux builds on trusted pushes.' >&2
    exit 2
fi
[[ -c /dev/kvm && -d /run/systemd/system && $(id -u) != 0 ]]
[[ $(git rev-parse HEAD) == "$GITHUB_SHA" && $RUNNER_TEMP == /* && $RUNNER_TEMP != / ]]
target=x86_64-unknown-linux-gnu
prefix="$RUNNER_TEMP/kithrail-daemon"
if [[ $1 == save ]]; then
    # The image and CPU builds each release the workspace build tree.
    mkdir -m 700 "$prefix" "$prefix/bin"
    install -m 700 "target/$target/debug/"{kithraild,kithrail-vm} "$prefix/bin/"
    (cd "$prefix/bin" && sha256sum kithraild kithrail-vm > ../binaries)
    exit 0
fi

[[ -d $prefix && ! -L $prefix && -O $prefix && -d $prefix/bin && ! -L $prefix/bin ]]
cpu="$RUNNER_TEMP/kithrail-cpu"
[[ -d $cpu && ! -L $cpu && -O $cpu ]]
install -m 700 "$cpu/$target/debug/kithrail-model" "$prefix/bin/"
[[ $(env -i PATH=/usr/bin:/bin "$prefix/bin/kithrail-model" --backend) == cpu ]]
(cd "$prefix/bin" && sha256sum kithrail-model >> ../binaries && sha256sum -c ../binaries)
cmp "$prefix/bin/kithrail-vm" /usr/local/libexec/kithrail/kithrail-vm
rm -rf -- "$cpu"

# Keep socket paths short, even on a runner with a long checkout path.
work=$(mktemp -d /tmp/krd.XXXXXXXX)
unit=kithrail-guest.socket
jails=/var/lib/kithrail/jails
# shellcheck disable=SC2329
finish() {
    local status=$?
    sudo -n systemctl stop "$unit" || status=1
    rm -rf -- "$work" "$prefix" || status=1
    exit "$status"
}
trap finish EXIT
for path in "$work" /var/lib/kithrail; do
    free=$(df -Pm "$path" | awk 'END { print $4 }')
    (( free >= 2560 ))
done
awk '/^MemAvailable:/ { enough = ($2 >= 1536 * 1024) } END { exit !enough }' /proc/meminfo
sudo -n systemctl start "$unit"
client=(sudo -n /usr/bin/setpriv --reuid="$(id -u)" --regid=kithrail --clear-groups --no-new-privs
        /usr/bin/env -i PATH=/usr/bin:/bin HOME="$work" TMPDIR="$work" LANG=C.UTF-8)
# Evaluate the effective UID after dropping privileges.
# shellcheck disable=SC2016
"${client[@]}" /bin/bash -euc '[[ $EUID != 0 && ! -w /dev/kvm && -w /run/kithrail-guest.sock ]]'

# The verifier kills only its own disposable daemon during the second of
# three checks. It refuses partial results and validates encrypted restore.
"${client[@]}" /usr/bin/python3 -IB scripts/verify_install.py "$prefix" \
    --headless --guest --baseline --crash-guest | tee "$work/trial"
grep -Fxq 'Interrupting temporary daemon during private check' "$work/trial"
grep -Fxq 'Verified encrypted recovery with evidence intact and execution disabled' "$work/trial"
sudo -n systemctl stop "$unit"
for lock in slot-1200000000 disk-allocation; do
    sudo -n test -f "$jails/$lock"
    sudo -n flock -w 10 "$jails/$lock" /usr/bin/true
done
remaining=$(sudo -n find "$jails" -mindepth 1 -maxdepth 1 ! -name slot-1200000000 ! -name disk-allocation -print -quit)
[[ -z $remaining ]]
(cd "$prefix/bin" && sha256sum -c ../binaries && cat ../binaries)
echo 'Hosted daemon recovered. Both locks are free and no guest workspace remains.'
