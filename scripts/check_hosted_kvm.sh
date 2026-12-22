#!/usr/bin/env bash
# Exercise the installed Linux boundary on a fresh GitHub-hosted VM only.
# No pull request code, user profiles, provider clients or repository tokens.
set -euo pipefail
if [[ ${GITHUB_ACTIONS:-} != true || ${RUNNER_ENVIRONMENT:-} != github-hosted ||
      ${GITHUB_EVENT_NAME:-} != push || ${GITHUB_REPOSITORY:-} != KithrailLabs/kithrail ||
      ${RUNNER_OS:-} != Linux || ${RUNNER_ARCH:-} != X64 ||
      ( ${GITHUB_REF:-} != refs/heads/ci/native-builds && ${GITHUB_REF:-} != refs/heads/main ) ]]; then
    echo "Use the host kit on a dedicated Linux machine. This check is only for disposable hosted builds." >&2
    exit 2
fi

if [[ ! -c /dev/kvm ]]; then
    echo "::notice::This hosted runner lacks /dev/kvm. No guest ran."
    echo "**KVM unavailable** on this hosted runner. Only compilation and host tests ran." >> "$GITHUB_STEP_SUMMARY"
    exit 0
fi
[[ $(id -u) != 0 && -d /run/systemd/system && $(git rev-parse HEAD) == "$GITHUB_SHA" ]]
work=$(mktemp -d "$RUNNER_TEMP/kithrail-guest.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
export TMPDIR="$work"
target=x86_64-unknown-linux-gnu
guest=x86_64-unknown-linux-musl

# Assemble unprivileged. Use only the pinned Alpine image and musl guest.
sudo -n apt-get install -y --no-install-recommends libarchive-tools 7zip zstd e2fsprogs
rustup target add --toolchain "$RUSTUP_TOOLCHAIN" "$guest"
CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
    cargo build --locked --target "$guest" -p kithrail-guest
python3 -B scripts/build_guest.py --arch x86_64 --binary "target/$guest/debug/kithrail-guest" \
    --output "$work/base" --cache "$work/alpine"
cargo test --locked --target "$target" --workspace --test appliance --lib --no-run --message-format=json > "$work/build.json"
test_binary() {
    jq -esr --arg name "$1" '[.[] | select(.reason=="compiler-artifact" and .target.name==$name and .executable) |
        .executable] | unique | if length==1 then .[0] else error("missing or ambiguous test binary") end' "$work/build.json"
}
tests=$(test_binary appliance)
runtime=$(test_binary kithrail_runtime)
[[ -x $tests && -x $runtime ]]
helper="target/$target/debug/kithrail-vm"
layers=(--no-compiler --display)
size=512
if [[ $GITHUB_REF == refs/heads/ci/native-builds ]]; then
    # This branch also qualifies Rust and the 3D diagnostic. The standard
    # runner has limited disk. Keep only the executables needed below before
    # assembling the larger image and leave room for the host safety reserve.
    install -m 0755 "$tests" "$work/appliance"
    install -m 0755 "$runtime" "$work/runtime"
    install -m 0755 "$helper" "$work/kithrail-vm"
    tests="$work/appliance"
    runtime="$work/runtime"
    helper="$work/kithrail-vm"
    cargo clean --target-dir target
    layers=(--blender)
    size=3584
fi
python3 -B scripts/devkit.py --arch x86_64 "${layers[@]}" --cache "$work/toolcache" \
    --root "$work/tools" --lock "$work/scripts.json"
rm -rf -- "$work/toolcache"
df -h "$work"
python3 -B scripts/build_tools.py build --root "$work/tools" --image "$work/base" \
    --output "$work/image" --max-mib "$size" --lock "$work/scripts.json"
rm -rf -- "$work/tools"

# Verify the release before reading it. The root installer independently
# verifies the two individual programs and all guest image files.
version=v1.18.0
archive=1ac8eec866dd5eea14efecf6323e22b23eea24054545338a5b34bc5bca6623cd
firecracker=b33f46cd6d88834cf6a4f8d184f08f219809c636236bffd286d233a60602a2ba
jailer=ddadbaa15b5c942271a83b7040ca7259c8ccf92a9e08d44cce0b86fa407ba460
curl -fsSL --proto '=https' --proto-redir '=https' --retry 3 --max-time 120 --max-filesize 16000000 \
    "https://github.com/firecracker-microvm/firecracker/releases/download/$version/firecracker-$version-x86_64.tgz" \
    -o "$work/release.tgz"
printf '%s  %s\n' "$archive" "$work/release.tgz" | sha256sum --check
for name in firecracker jailer; do
    tar xOzf "$work/release.tgz" "release-$version-x86_64/$name-$version-x86_64" > "$work/$name"
done

# Fresh root-owned staging, with no writable ancestors. Never grant the
# test process KVM access. It must use the ordinary socket and host policy.
kit=$(sudo -n mktemp -d /root/kithrail.XXXXXXXX)
sudo -n install -d -m 0755 "$kit/image"
sudo -n install -m 0644 packaging/linux/install-host.py packaging/linux/kithrail-guest{.socket,@.service} "$kit/"
sudo -n install -m 0755 "$helper" "$work/firecracker" "$work/jailer" "$kit/"
sudo -n install -m 0444 "$work/image/"{kernel,image.json,initramfs.gz,tools.ext4} "$kit/image/"
rm -rf -- "$work/image"
sudo -n groupadd --system kithrail
sudo -n /usr/bin/python3 -I -B "$kit/install-host.py" install \
    --firecracker "$kit/firecracker" --firecracker-sha256 "$firecracker" \
    --jailer "$kit/jailer" --jailer-sha256 "$jailer" --uid-start 1200000000 --slots 1
sudo -n systemctl start kithrail-guest.socket
# Called by the EXIT trap, including after a failed guest test.
# shellcheck disable=SC2329
finish() {
    local result=$?
    if ((result != 0)); then
        sudo -n journalctl --no-pager --lines=40 -u 'kithrail-guest@*.service' || true
    fi
    sudo -n systemctl stop kithrail-guest.socket
    rm -rf -- "$work"
}
trap 'finish' EXIT

# The runner image, installed services and staging tree are discarded with
# the VM. The guest should never see the host-only environment marker.
check_guest() {
    local binary=$1 started remaining
    shift
    sudo -n /usr/bin/setpriv --reuid="$(id -u)" --regid=kithrail --clear-groups --no-new-privs \
        /usr/bin/env -i PATH=/usr/bin:/bin HOME="$work" TMPDIR="$work" HOME_ACCESS_TOKEN=host-only-marker \
        KITHRAIL_VM=/usr/local/libexec/kithrail/kithrail-vm KITHRAIL_IMAGE=/var/lib/kithrail/image \
        "$binary" --ignored --exact "$@" --test-threads=1 --nocapture | tee "$work/results"
    grep -Fq "test result: ok. $# passed; 0 failed" "$work/results"

    # Check between clients. Starting a replacement before this check could
    # let the next launch clean up after the previous client and mask a leak.
    started=$(date +%s%3N)
    sudo -n test -f /var/lib/kithrail/jails/slot-1200000000
    sudo -n flock -w 10 /var/lib/kithrail/jails/slot-1200000000 /usr/bin/true
    remaining=$(sudo -n find /var/lib/kithrail/jails -mindepth 1 -name 'job-*' -print -quit)
    if [[ -n $remaining ]]; then
        echo "A temporary jail remained after guest shutdown." >&2
        return 1
    fi
    echo "Checked for a free jail slot and empty workspace in $(( $(date +%s%3N) - started )) ms."
}

check_guest "$tests" actual_private_guest actual_installation_diagnostic
check_guest "$tests" interruption::cancel_running_check
check_guest "$tests" interruption::lost_controller
# A fresh launch in the same slot verifies it can be reused after interruption.
check_guest "$tests" actual_private_guest
# Use only synthetic repositories and a guest X11 session. A planted image
# and an application that never draws the requested scene must both fail.
check_guest "$tests" actual_pinned_provenance actual_copy_on_write_sources actual_private_display
if [[ $GITHUB_REF == refs/heads/ci/native-builds ]]; then
    check_guest "$runtime" tests::executable_rust_reviewer_challenge
    echo "**Rust checks passed** on all six edits, including three known defects, inside Firecracker." >> "$GITHUB_STEP_SUMMARY"
    check_guest "$tests" actual_graphics_diagnostic
    check_guest "$tests" actual_blender_diagnostic
    echo "**3D checks passed** with native Godot rendering and an independent Blender round trip inside Firecracker." >> "$GITHUB_STEP_SUMMARY"
fi
# Deterministic provider replies, actual encrypted loopback sync and protected
# guest checks. No account or publication credentials enter these fixtures.
check_guest "$runtime" tests::executable_reviewer_challenge tests::search::search_rejection_credit_handoff_and_recovery
echo "**KVM passed** with private edits, interruption, scoped Git input, verified pixels and a five-peer correction." >> "$GITHUB_STEP_SUMMARY"
