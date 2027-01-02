# Running Kithrail

This guide covers the v1 preview. For the full desktop walkthrough, [try the coding example](getting-started.md#try-one-coding-task) or [move a first task](getting-started.md#move-a-first-task) in proposal mode. Check [what has been exercised](verification.md) before granting ongoing access. Keep the software, model worker and guest image from the same build together.

See the [native build matrix](native-builds.md) for architecture coverage and the [project controls](project-controls.md) for idle guest offers, independent operators and evidence recovery.

For private test profiles, [Core identity, recovery and optional rewards](kithrail/CORE.md) covers device recognition, agent retirement, local compute limits, signed work evidence and an optional scheduler.

## Installed files and profiles

| Platform | Programs | Profile | Packaged resources |
| --- | --- | --- | --- |
| Apple Silicon | `~/Applications/Kithrail.app/Contents/MacOS` | `~/Library/Application Support/Kithrail` | `Contents/Resources/kithrail` |
| Linux x86-64 and ARM64 | `~/.local/opt/kithrail/bin` | `$XDG_DATA_HOME/kithrail` or `~/.local/share/kithrail` | `share/kithrail` inside the installation |

The examples below use `kithraild` from the selected installation. On macOS set `PATH="$HOME/Applications/Kithrail.app/Contents/MacOS:$PATH"` in the current shell. On Linux use `PATH="$HOME/.local/opt/kithrail/bin:$PATH"`. A terminal started by a different operating system user will see a different profile.

The dashboard connects to a running personal daemon without changing its peer settings. A new desktop profile starts with direct connections and no public relay. To start privately, run `kithraild serve --offline` in the foreground before opening the dashboard on the same profile. This turns off peer transport. Provider and download settings remain separate.

If the daemon stops, both **Reconnect** and a fresh dashboard launch remember direct or offline mode on this computer. Restored backups and older profiles without a recorded choice open offline. Check **Resources → Peer status**. To switch modes when the node is idle, stop the existing service with `kithraild shutdown`, wait for it to exit and start `kithraild serve` for direct connections or `kithraild serve --offline` to stay private. Use the same profile in both commands. For a managed service, change its launch settings and restart it through its service manager.

Use `--port 45220` for a fixed UDP port or leave it unspecified to try saved ports before assigning new ones. An optional `--relay https://relay.example.org` selects your own iroh relay. For a fixed port, relay or [loopback session](#connect-a-second-device), restart the daemon with its original settings before reconnecting. The desktop cannot recreate custom settings automatically.

`kithraild doctor` inspects the default installation with no running daemon, profile initialization, credentials or network. Use `doctor --verify` to read and hash the guest files and installed models. The dashboard’s **Setup guide → Installation checks** uses the currently configured VM and resource limits. The host checks detect the platform components. For a direct test use **Test private VM** or `kithraild check-guest` with the daemon running. The test reserves a single local slot and runs only when the machine has no other job in progress. It can run while background contributions are disabled. It honors the node's power, schedule, thermal, memory, CPU and storage limits. It starts two guests one after another using up to one core, 512 MiB of memory and a 128 MiB writable disk each. Each guest runs the same fixed check on random sample data. This checks a non-root user, loopback, writable private storage and removal. Cancel from the dashboard or use `kithraild stop` for an emergency stop. A separate project baseline tests actual project inputs and tools. Missing optional weights are reported separately from invalid files.

With a `--game` image, select **Render test scene** in the same panel or run `kithraild check-graphics`. A private guest builds the sample station shelter and renders it in Godot. The dashboard shows the verified frame. The CLI returns the frame digest, visible roof and wall pixel counts, geometry and resource limits. On a Linux x86-64 worker built with `--blender`, **Compare Blender export** or `kithraild check-graphics --blender` also checks the exported geometry and compares two renders. Each run uses up to one core, 1.5 GiB of memory, 256 MiB of writable disk and 180 seconds within your limits. No project, provider account or local weights are required. The panel shows when a test must wait. A cancelled test must be started again.

`kithraild status` shows this node. `kithraild status --project PROJECT` includes the selected project. On large projects a response with `compact` set to true carries board summaries. Use `kithraild status --project PROJECT --focus ID` to fetch the complete details of a task or candidate. The dashboard does this when you open an item. `kithraild stop` interrupts work and keeps synchronization online. `kithraild shutdown` stops the daemon. Closing the dashboard does not revoke grants. The Mac bundle does not install a login item. Start it after login if you want to contribute again.

## Build from source

Build natively in the source checkout. The packager stages source copies, the UI, build output and test dependencies under the system temporary directory. A reusable `--cache` must be outside this project. Set `TMPDIR` to a private local filesystem with ample space. A first build can download Rust and Node dependencies, the Linux kernel and development tools. Plan for tens of GiB of temporary storage and several GiB for an installed development image. Keep spare space for guest disks.

The default package includes the signed model catalog and **no weights**. To bundle approved local files, use `--weights FILE` for the orchestration model or `--team-weights DIRECTORY` for all four catalog files. Only `--include-orchestrator` requests a weight download during packaging. Review the model licenses before choosing any of these options.

- Use Rust and Cargo with rustup, Python 3.11 or newer, a native C/C++ toolchain, CMake, pkg-config, Perl, Git at `/usr/bin/git`, bsdtar, 7zz or 7z, zstd and mke2fs (e2fsprogs). Rust 1.99.1 is the tested toolchain. The dashboard uses Node 22.13 or later and npm.
- On a Mac, install Xcode command line tools and librsvg for `rsvg-convert`. Select Xcode with Metal tools for precompiled shaders. When the Metal compiler is absent the worker compiles shaders at runtime. This adds startup time. The packaged VM helper carries the virtualization entitlement. A local ad hoc signature is the default. Distribution signing and notarization are separate release steps.
- On Linux, install the [Tauri desktop prerequisites](https://v2.tauri.app/start/prerequisites/) for the target distribution including WebKitGTK 4.1, or use `--headless`. Local inference requires `/usr/bin/bwrap` and unprivileged namespaces under the service account. A desktop profile requires an unlocked Secret Service. For CUDA builds the CUDA SDK, suitable driver and functioning NVIDIA devices are required. The Linux host setup below is separate from the application build.

Before testing, [choose a quiet test window](verification.md#choose-a-quiet-test-window). The build and VM diagnostics start immediately. For model trials, connect AC power and leave the computer idle. In model trials, `--while-active` explicitly allows generation and automatic VM work during use. `--headless` only skips the dashboard.

### Apple Silicon

#### Local team without a wallet

Start in a trusted, clean source export without Git metadata. Install the `aarch64-unknown-linux-musl` target ahead of time with `rustup target add aarch64-unknown-linux-musl`. Set `WEIGHTS` to the directory containing the four approved GGUF files named in [the signed catalog](../crates/inference/catalog.json). Set `BUILD_CACHE` to a prepared private package cache outside the source tree. Use a new destination.

```sh
PACKAGE="$HOME/Applications/Kithrail.app"
python3 -B scripts/package.py --offline --cache "$BUILD_CACHE" --backend cpu --display \
  --team-weights "$WEIGHTS" --output "$PACKAGE"
```

This build needs cached Cargo, npm, guest and tool dependencies. For a first build, omit `--offline` only if you approve fetching those dependencies. The team weights still come from the supplied directory.

Follow [package verification](#verify-a-private-core-package-before-launch) with `SOURCE` set to the build’s clean export and check the Mac signature. After verification, rehearse with a disposable profile. This starts guests immediately. Check that all four models report `verified` in the preflight output.

```sh
python3 -IB scripts/verify_install.py "$PACKAGE" --headless --guest --baseline
```

To exercise model selection, review and bundle export before opening your own profile, run the [offline coding scenario](verification.md#run-the-offline-coding-scenario). For a single draft instead, add `--draft` to the installation rehearsal. It needs a verified orchestration model and never provisions one.

1. For a fresh Kithrail profile, start `"$PACKAGE/Contents/MacOS/kithraild" serve --offline` **before** opening the app. Leave that terminal running. If you already have a profile, review [upgrade precautions](#upgrade-an-existing-node) and [peer settings](#installed-files-and-profiles) first.
2. Open that copy of Kithrail and choose **No, continue without rewards**. Look for **Peer sync is off** under **Resources → Peer status**. The daemon’s `--offline` flag only disables peer transport. Leave hosted providers, discovery downloads and publication disabled.
3. Choose **Try example → Create example → Set up local team**. Leave hosted providers unchecked. Confirm each recommendation says **Installed**. If asked to download weights, cancel and inspect the installation. Follow [the coding exercise](getting-started.md#try-one-coding-task) through review and export. For a [first real objective](getting-started.md#move-a-first-task), use a local-only project in proposal mode with checks that need no extra downloads.
4. Closing the dashboard leaves permitted work running. To stop, close the dashboard and run the following in another terminal under the same user and profile. The first command interrupts work and disables contributions. The second exits the daemon.

```sh
"$HOME/Applications/Kithrail.app/Contents/MacOS/kithraild" stop
"$HOME/Applications/Kithrail.app/Contents/MacOS/kithraild" shutdown
```

#### Optional Godot build

With the same Rust target installed, build a separate Metal package for local graphics testing. The private receipt checker excludes game tools. This example permits dependency downloads and includes no model weights by default.

```sh
GAME_PACKAGE="$HOME/Applications/Kithrail-Game.app"
python3 -B scripts/package.py --backend metal --game --output "$GAME_PACKAGE"
python3 -IB scripts/verify_install.py "$GAME_PACKAGE" --headless --guest --graphics godot --baseline
```

### Linux ARM64

Build the CPU package on an ARM64 Linux host. Check that `uname -m` prints `aarch64` and `getconf PAGESIZE` prints `4096` before preparing a Firecracker worker. Physical Linux ARM64 KVM isolation, desktop operation and CPU model execution still require qualification on the intended machine. Keep automatic work disabled during setup.

```sh
rustup target add aarch64-unknown-linux-musl
python3 -B scripts/package.py --headless --backend cpu --output "$HOME/.local/opt/kithrail"
```

For a disconnected build, preinstall the Rust target and use `--offline --cache "$BUILD_CACHE"` with the matching Cargo, guest and tool archives available. A desktop build also needs the frontend cache and Linux desktop dependencies. Omit `--headless` to build it. The [transfer archive](#transfer-a-linux-worker), CUDA, Blender and the full game pilot require Linux x86-64. Use a new destination and [verify the package](#verify-a-private-core-package-before-launch) before [host setup](#linux-host-setup).

### Linux x86-64

```sh
rustup target add x86_64-unknown-linux-musl
python3 -B scripts/package.py --headless --output "$HOME/.local/opt/kithrail"
```

For a desktop omit `--headless`. For an NVIDIA worker add `--backend cuda`. CPU is the default. All destinations must be new. An existing installation is never overwritten. Keep the old installation and a verified backup through an upgrade. For the same installation path, stop the old daemon before replacing program files. A service manager may need to be stopped separately.

### Upgrade an existing node

Version 0.1.16 uses encrypted database schema 7. Opening an earlier profile upgrades its database, including when the dashboard starts a stopped node. **Before first launch**, open your earlier version, stop work and use **Control center → Save backup…**. Export the recovery key to a separate, secure location. Verify both files and the device ID. If an older standard node is still running when you open the new dashboard, you can also use **Back up before updating** on the upgrade screen. Verification works on a temporary copy.

On the first open of an older database the daemon creates a private encrypted file named `before-v7-<id>.kithrail-db` next to the database. It uses the device’s existing recovery key. The daemon checks the file and saves it before changing the schema. Leave room for one complete copy plus temporary space for rebuilding the search index. The daemon replays signed records to identify the latest project and organization pauses or resumes. A failed copy or an unverifiable saved pause stops migration. The dashboard waits up to 90 seconds for startup. If a large history takes longer, leave the service running and reconnect once the migration finishes. **Control center → Backup and recovery** shows the filename, size and date while the file remains in place. New installations and recovery checks do not create this copy. An on-device copy cannot protect against losing the device. Keep the verified off-device backup and the separate key.

An earlier daemon cannot open schema 7. Finish upgrading all peers before resuming work. During a rolling upgrade, a 0.1.15 peer may already hold every signed record but still show a conflict for a correction saved after a failed integration check. Version 0.1.16 rebuilds that view on the first open, even when there is nothing left to synchronize. The replay preserves signed pause decisions and authorship. It grants no new approvals or publication authority. Keep any older rollback files until you have verified the upgrade.

To roll back before any new activity, shut down the new daemon, keep its profile safely offline, and use the old build to restore the verified **pre-upgrade** backup into an empty destination. Only one machine may run as this identity. If the node has signed more events since backup, avoid reusing an earlier sequence number. Recover the latest state with a compatible build or enroll a replacement device before resuming work.

When the dashboard finds an older node running, it shows the two versions and the device ID. A standard desktop node can be upgraded with **Stop local work** followed by **Restart paused node**. This interrupts running jobs, so first check the current dashboard if you need to wait for them. The new dashboard waits for setup and local jobs to finish and rechecks the identity and pause before requesting shutdown. The new process first opens the existing device key under its own signature. If your credential store asks, verify the request comes from the newly installed `kithraild`. A missing key or denied prompt leaves the old node running. The restarted node preserves its online or offline mode. Contributions remain disabled until you enable them. To keep custom networking or a managed service, restart it using its original launch settings. When a standard packaged node moves to another directory, Kithrail pauses local work. Select **Review installation change**, verify both locations and approve only a trusted package. **Verify and switch** checks the new guest image and affected model weights, updates the paths together and keeps contributions disabled. Use **Check setup** before enabling work again. Custom worker installations need a separate review. On a headless node, run `kithraild relocate` to see the pending change, then `kithraild relocate --confirm CHANGE_ID` with its exact ID. Keep the earlier installation until you have checked the result.

| Package option | What it changes |
| --- | --- |
| `--minimal-image` | Networkless base image without the developer tools |
| Default development image | Rust 1.99.1, Cargo, Python 3, Bash, Git and Make |
| `--display` | Adds private Xvfb software graphics |
| `--game` | Adds the display layer and standard Godot 4.7.2 |
| `--blender` | Adds the game layer and Blender 5.1.2 on Linux x86-64 |
| `--studio-registry PATH --pilot-sha256 HASH` | Adds the game layer and the pinned Rust dependencies for portable Studio export tests on Apple Silicon or Linux x86-64 |
| `--pilot PATH --pilot-sha256 HASH` | Adds all Linux x86-64 game tools, including Blender, and the pinned game dependency registry |
| Default package | Includes the signed catalog and inference runtime. Weights are selected at setup. |
| `--include-orchestrator` | Download and include the signed Qwen3 0.6B orchestration model |
| `--weights FILE` | Use the matching local Qwen3 0.6B Q8_0 GGUF |
| `--team-weights DIR` | Bundle all four local models from the signed catalog using their exact GGUF filenames. About 5.7 GiB total. No additional model transfer or provider login is needed at setup. |
| `--offline` | Use existing Cargo, npm, appliance and tool caches. Use `--weights` or `--team-weights` to include local files. |
| `--reuse-tool-image IMAGE_DIR MANIFEST_SHA256` | Reuse the tools disk from an approved build. Pass the previously recorded SHA-256 of its `image.json` and the same tool options. The packager rebuilds the inventory, checks the pinned manifest, architecture and disk bytes, and builds a new guest and kernel bundle. |
| `--no-weights` | Explicitly omit bundled weights. This is the default. |
| `--stock-inference` | Compare the original mistral.rs embedding layer and Candle CPU kernels with the optimized package. This disables the row lookup, file mapping and Apple Silicon dot product changes. |

The packager checks each archive against the Cargo lockfile before modifying a temporary build copy. Qwen3 and Qwen2.5 Coder CPU workers decode only the token rows needed from the original quantized table. GPU lookup and model grants are unchanged. A direct Cargo build in `workers/inference` or packaging with `--stock-inference` uses the upstream loaders. For offline builds, retain the locked `mistralrs-core-0.8.1.crate` and `candle-core-0.10.2.crate` in Cargo’s cache. The packager leaves registry sources untouched.

On macOS, the daemon attempts to make a private [APFS clone](https://developer.apple.com/library/archive/documentation/FileManagement/Conceptual/APFS_Guide/FAQ/FAQ.html) in the worker’s temporary directory. It verifies the clone and grants the CPU sandbox read access to that file. The optimized worker can [map its immutable pages](https://developer.apple.com/library/archive/documentation/Performance/Conceptual/FileSystem/Articles/MappingFiles.html) so macOS can reclaim them. The daemon unlinks the clone after initialization. When cloning is unavailable, for example across volumes, Kithrail verifies the cached file and uses the copying reader. The same memory checks and owner limits apply either way.

The Apple Silicon build uses signed integer dot products for selected Q4_K, Q5_K, Q6_K and Q8_0 CPU operations when the target supports NEON and dot products. This path needs Rust 1.98 or later. On one thread, a mapped Q8_0 prompt can reuse a weight across eight input rows. The Q4_K, Q5_K and Q6_K formats can process four independent prompt rows at once. Smaller requests, parallel calls and the final incomplete group use the ordinary row loop. Scaling and floating point addition stay in their original order. The daemon still enforces each interruption, thread reduction and memory check.

### Check Rust notices

The packagers read the local Cargo archive cache. They report missing archives and supplemental texts and do not fetch them for this step. A local build can cover only the inputs you have. To check the full set, run the following optional preparation from the trusted checkout. Use a new directory outside the repository and Cargo home. This step contacts the public crate registry and GitHub's raw file service. It checks each downloaded file against a pinned digest without installing or running it.

```sh
python3 -IB scripts/prepare_notices.py --output "$NOTICE_CACHE"
python3 -IB scripts/rust_notices.py --extra-notice-cache "$NOTICE_CACHE" \
  --require-all-archives --require-upstream
```

Add `--extra-notice-cache "$NOTICE_CACHE" --require-all-archives --require-upstream` to the selected `scripts/package.py` or `scripts/worker_kit.py` command. These options work with `--offline`. Keep the same Cargo cache for both steps. Verify the installation receipt as described below. Set `LICENSES` to `$PACKAGE/Contents/Resources/kithrail/licenses` on macOS or `$PACKAGE/share/kithrail/licenses` on Linux. Reconstruct the notices and compare the installed files byte for byte.

```sh
python3 -IB scripts/rust_notices.py --extra-notice-cache "$NOTICE_CACHE" \
  --require-all-archives --require-upstream --check "$LICENSES"
```

Read `separate_review` in the [notice report](THIRD_PARTY.md#rust-notice-inventory) before redistribution. A successful comparison can still leave declarations requiring review.

## Verify a private Core package before launch

Run the [receipt checker](../scripts/verify_bundle.py) from an independently trusted checkout matching the release version. It reads regular files on macOS or Linux without executing package code. Use a new, empty private working directory, an unmodified source export with no Git metadata or build output, and a stable copy of the package. Keep the receipt outside both trees.

On the build computer, point `SOURCE` to the exact clean tree used by `scripts/package.py`. The following command writes a new owner-only receipt and prints its SHA-256 digest. It refuses to replace an existing receipt.

```sh
python3 -I -B scripts/verify_bundle.py create \
  --source "$SOURCE" --bundle "$PACKAGE" --receipt "$PRIVATE/core.json"
```

Send the digest through a separately authenticated channel. On the receiving computer, obtain the trusted digest independently of the downloaded package and receipt. Do not derive it from the downloaded files. Use a fresh folder, preserve file permissions during transfer and keep other users from modifying the files during inspection or launch.

```sh
python3 -I -B scripts/verify_bundle.py verify \
  --bundle "$PACKAGE" --receipt "$PRIVATE/core.json" \
  --sha256 "$TRUSTED_RECEIPT_SHA256" --source "$SOURCE"
```

Verification compares the complete file set, permissions, source and dependency locks, guest manifest, tools, approved weight hashes and packaged scripts. If you omit the optional `--source` at verification, the result explicitly reports `source_checked: false`. A match checks integrity against the approved bytes. It cannot establish who compiled them or prove that the compiler produced the binaries from the recorded source.

The checker covers ordinary Apple Silicon and Linux ARM64 and x86-64 packages, including headless Linux, minimal images and standard developer images with optional display support. Check that the receipt reports `linux-aarch64` with the CPU backend or `linux-x86_64` with the selected backend. Linux programs, the VM helper, kernel and tool layer must match the guest architecture. The checker rejects extra layers such as private registries, game tools, separately bundled Linux kits and experimental inference variants. Never add a private project file or a credential to a release package. Keep any receipt private.

On macOS, separately run `codesign --verify --deep --strict "$PACKAGE"`. Ad-hoc signatures support local testing. Public distribution still requires trusted publisher signing and notarization. After the integrity checks, use [the isolated installation rehearsal](../scripts/verify_install.py) with disposable profiles.

Both the Mac packager and Tauri read the build counter from `bundle.macOS.bundleVersion` in `desktop/src-tauri/tauri.conf.json`. Increase that counter for each distributed build, including rebuilds of the same public version. The private receipt checker compares both version fields and checks the desktop configuration against the trusted checkout.

## Optional macOS login and crash recovery

A personal [launchd agent](https://developer.apple.com/library/archive/documentation/MacOSX/Conceptual/BPSystemStartup/Chapters/CreatingLaunchdJobs.html) can start the daemon when you log in and restart it after failure while the dashboard is closed. It runs under your account, ends at logout and does not wake a sleeping Mac. Existing permissions, account holds, leases, checkpoints and hardware limits still apply. This is an optional operator procedure. Packaging and opening the dashboard never register a job.

Use an Apple Silicon Mac, an [independently verified package](#verify-a-private-core-package-before-launch) at its final location, and the existing default personal profile with Keychain. Leave custom ports, loopback, relays, other profiles and key-file installations on their original startup procedure. Before switching, make an encrypted backup, record the current device ID with `kithraild identity`, finish or checkpoint work and choose **Stop local work**. Confirm contributions are disabled. Close the dashboard, run `kithraild shutdown` and wait for normal exit. Use the same personal login throughout. Never use `sudo`.

**Preview first.** These commands use the [packaged renderer](../packaging/macos/node_service.py). Set `app` to your installed bundle. The default `offline` option saves an offline peer choice when the service starts. Choose `saved` before rendering to preserve the earlier direct or offline choice. A missing saved choice stays offline and custom modes require manual startup. Offline peers and permission to contact providers, repositories or download servers are separate controls.

```sh
umask 077
app="$HOME/Applications/Kithrail.app"
daemon="$app/Contents/MacOS/kithraild"
renderer="$app/Contents/Resources/kithrail/packaging/macos/node_service.py"
transport=offline
label=com.kithraillabs.kithrail.node
domain="gui/$(id -u)"
folder="$HOME/Library/LaunchAgents"
target="$folder/$label.plist"
preview=$(mktemp -d "${TMPDIR:?}/kithrail-agent.XXXXXXXX")
draft="$preview/$label.plist"
python3 -IB "$renderer" --bundle "$app" --transport "$transport" > "$draft"
plutil -lint "$draft"
plutil -p "$draft"
```

Check the executable, profile, transport and restart policy. The renderer reads file metadata and bundle information. It never opens the encrypted store or accesses credentials. The job uses a direct argument list, requests mode `077` for the creation mask and throttles repeated launches to a 60-second interval. No login secret belongs in the property list.

**Enable only after review.** From the same shell, run this block to add the job for this login and future logins. Stop if the destination already exists, another daemon is active or any step fails. If macOS asks about background activity, check the program and account before enabling it.

```sh
(
  set -eu
  python3 -IB "$renderer" --bundle "$app" --transport "$transport" --check "$draft"
  mkdir -p "$folder"
  test ! -L "$folder"
  test ! -e "$target"
  test ! -L "$target"
  set -C
  cat "$draft" > "$target"
  python3 -IB "$renderer" --bundle "$app" --transport "$transport" --check "$target"
  launchctl bootstrap "$domain" "$target"
)
```

Remove your preview with `unlink "$draft"` and `rmdir "$preview"` after reviewing the result, even if you declined installation. After startup, run `launchctl print "$domain/$label"`, `"$daemon" identity` and `"$daemon" status`. Before re-enabling contributions, compare the full device ID, peer mode and paused state with your expectations, then check again after login. Keychain and OS permissions may require interaction. A missing profile or an already locked node leaves this job stopped. A failed startup can trigger a retry. Unload the job before diagnosing repeated failures or changing the installation.

* **Pause work across restarts.** `"$daemon" stop` persists the local stop and interrupts active tasks. Re-enable only after reviewing the affected projects.
* **Stop the process.** `"$daemon" shutdown` exits cleanly. The job stays stopped until the next login or `launchctl kickstart "$domain/$label"`. Opening the dashboard before restarting the job can start a separate, unsupervised daemon.
* **Remove or upgrade.** Stop work, shut down the process, then run `launchctl bootout "$domain/$label"`. Verify the exact installed file again with `python3 -IB "$renderer" --bundle "$app" --transport "$transport" --check "$target"`. Only after successful verification, remove that file with `unlink "$target"`. Leave the application, profile, Keychain and other jobs untouched. To change the bundle or mode, repeat the preview after [upgrading the node](#upgrade-an-existing-node). No new service registration follows from an upgrade.

## Transfer a Linux worker

If the installed desktop includes a worker, open **Setup guide → Installation checks → Save Linux worker**. The equivalent local command is `kithraild export-worker "$HOME/kithrail-linux-x86_64.tar.gz"`. The export verifies the bytes before saving to a new file and never opens your project database. It contains the headless CPU programs, local model files selected at packaging, a guest image, the host service kit and operator documentation. Full builds also include an x86-64 Tauri dashboard. No project access, SSH sessions or publishing credentials travel with it.

Transfer the archive privately to a trusted x86-64 Linux computer. Compare its SHA-256 with the trusted value from the exporting app through an independent channel **before extraction**. As the ordinary account that will run Kithrail, extract only to a new directory. These commands assume the archive has already been verified and `$ARCHIVE` is its absolute path.

```sh
sha256sum "$ARCHIVE"
# Stop here until the full digest matches the trusted value.
mkdir -p -m 700 "$HOME/.local/opt"
mkdir -m 700 "$HOME/.local/opt/kithrail" &&
  tar --extract --gzip --no-same-owner --strip-components=1 --file "$ARCHIVE" --directory "$HOME/.local/opt/kithrail" &&
  (cd "$HOME/.local/opt/kithrail" && sha256sum --check --quiet SHA256SUMS)
```

Confirm that both extraction and verification succeeded. Stop on any mismatch. Read the installed guide in `share/kithrail/docs/operations.md`. The worker can start with no active grants. Follow [Linux host setup](#linux-host-setup) before enabling work. After service installation, these checks exercise the private guests and encrypted recovery without generating a model response.

```sh
PREFIX="$HOME/.local/opt/kithrail"
"$PREFIX/bin/kithraild" doctor --verify
python3 -B "$PREFIX/share/kithrail/scripts/verify_install.py" "$PREFIX" --headless --guest --baseline
```

If `bin/kithrail-desktop` is present, you can run it in a graphical session as the same ordinary account. The transferred desktop build targets GNU/Linux with glibc 2.34 or later. It uses GTK 3, WebKitGTK 4.1, Wayland client libraries, D-Bus, desktop portals for file selection and an unlocked Secret Service for credentials. An Ayatana indicator or AppIndicator library adds a tray menu. For a headless computer, run `bin/kithraild serve` and use the command line or connect a trusted peer. Only the graphical app needs the display libraries.

To assemble this archive from source, `scripts/worker_kit.py` accepts trusted static x86-64 Linux musl builds of the daemon, VM helper, guest and CPU model worker. Use `--binaries` for the first three, `--model-worker` for the fourth and `--native-bin` for the matching local daemon that verifies the signed model catalog. Optionally pass `--desktop` with a matching x86-64 GNU/Linux build of `kithrail-desktop` for this version. With `--desktop`, install Node and npm for the locked frontend dependencies and notices. Offline packaging requires their cached archives. Pass `--stock-inference` only if the worker was built without the CPU lookup patch. The script checks the ELF files, constructs the image and re-reads every archive entry against the build manifest. For an app with a built-in export supply `--linux-kit FILE --linux-kit-sha256 DIGEST` to `scripts/package.py`. Do not include profiles, private forks or personal settings in a distribution.

### Carry a model to an offline peer

If the receiving computer already has a model, use that copy. For missing models, 0.1.1 supports `provision --from-file`. The exporting computer's bundled files are under `Kithrail.app/Contents/Resources/kithrail/models` on a Mac or `share/kithrail/models` on Linux. Check the model's license, then transfer only the approved GGUF files. Keep profile folders, credentials and keys on their original computer.

On the receiving computer, use `kithraild catalog` to find the model identifier and expected SHA-256. For example, to import the Qwen3 1.7B reviewer from a local drive, run the following as the node user.

```sh
kithraild provision --model qwen3-1.7b-q8 --quota-mib 1900 \
  --from-file "/path/to/Qwen3-1.7B-Q8_0.gguf"
kithraild doctor --verify
```

The offline path has no download fallback. It stages a bounded copy, checks the GGUF header, length and digest against the receiver's signed catalog, and installs it under its content hash. A verified copy is reused. A bad existing file stops the import. This command grants no execution or project access. Omit `--from-file` only to request a network download.

## Linux host setup

Keep the daemon unprivileged. On a dedicated, trusted worker, the administrator should review the installed `host` kit before granting access. It defines a socket-activated service that creates a jail per guest. Read [Firecracker production host setup](https://github.com/firecracker-microvm/firecracker/blob/main/docs/prod-host-setup.md) when selecting the host kernel and mitigation policy.

1. Use a systemd host with 4 KiB pages, hardware virtualization enabled, `/dev/kvm`, cgroups v2 with CPU, memory and PID controllers, and a dedicated non-root `kithrail` group. Grant membership only to trusted node operators. Reserve a contiguous range of unused jail UIDs and GIDs outside login, container and subordinate ID allocations.
2. Review and copy the entire `host` kit and verified upstream Firecracker and jailer binaries to a root-owned tree with no writable ancestors for other users. Select matching Linux `aarch64` or `x86_64` builds for the actual host and guest. The ARM64 kernel must declare 4 KiB pages. The package deliberately excludes these two privileged upstream programs. Obtain and verify both hashes independently.
3. Review `python3 -I -B install-host.py --help` from that tree. Run `inspect` to print the file and policy manifest. Run `check` as the administrator for a non-installing preflight. Use these arguments with each action, replacing the environment variables with the verified paths, hashes and unused first ID.

```sh
python3 -I -B install-host.py check \
  --firecracker "$FIRECRACKER" --firecracker-sha256 "$FIRECRACKER_SHA256" \
  --jailer "$JAILER" --jailer-sha256 "$JAILER_SHA256" \
  --uid-start "$FIRST_JAIL_ID" --slots 2 --cores 2 --memory-mib 1024 \
  --disk-mib 512 --pids 128 --seconds 600
```

4. Size the hard limits for the desired workloads before replacing `check` with `install`. The example is for small projects. The pilot needs a much larger disk, memory and timeout. Installation writes under `/usr/local/libexec/kithrail`, `/var/lib/kithrail`, `/etc/kithrail` and `/etc/systemd/system`. Installation leaves the socket disabled. On approval, the administrator can run `systemctl enable --now kithrail-guest.socket`. Start a new login session for group changes.
5. Run `python3 -B scripts/verify_install.py "$HOME/.local/opt/kithrail" --headless --guest --baseline` from the source checkout as the unprivileged user. For a transferred package use the [installed checker](#transfer-a-linux-worker). Treat any missing isolation feature, unavailable kernel device or guest failure as a blocker. Avoid adding the daemon to the KVM group or relaxing directory permissions to work around errors.

**Optional local draft.** If the package includes the orchestration model, add `--draft` from a current Linux login session with working idle reporting. The checker compares `XDG_SESSION_ID` with the caller's session reported by `loginctl`. The daemon still waits for ten idle minutes on AC power. This reading covers the selected session. Choose a quiet window for everyone using the machine.

A headless service can have no login session, even on an unused machine. Leave out `--draft` and `--crash-worker` for the checks above. Never copy a session ID from another login. On dedicated hardware with the owner's explicit permission, `--draft --while-active` allows the disposable test to generate during use. Power, load and storage limits remain in force. This permission ends with the test. A persistent node has [separate enrollment controls](#headless-enrollment).

The Linux installer includes a read-only inventory of the administrator’s VM ceilings at `/var/lib/kithrail/image/host-limits.json`. In **Setup guide** or **Control center → Edit limits → Guest and model limits**, check that CPU, memory, writable disk, processes and time fit those ceilings. A setting above the ceiling stops new project work on this node. Select a value that still meets the project requirements or choose a different peer. Older kits can lack this inventory. The service enforces its private policy on every launch.

**Linux memory limits.** In **Resources → Hardware**, compare the available host RAM with the Linux service limit and remaining memory. The scheduler uses the smaller budget. It checks the daemon’s [cgroups v2](https://docs.kernel.org/admin-guide/cgroup-v2.html) hierarchy at the standard mount, including parent slices. A sibling service can use part of a shared limit. Kithrail treats both `memory.high` and `memory.max` as ceilings for scheduling. It subtracts `memory.current` at each level and uses the smallest remainder, without assuming that cached pages can be reclaimed. This is deliberately conservative. A damaged or unreadable limit stops work until the monitor can read it again. A system without the v2 hierarchy still uses its host readings. These checks are separate from the Firecracker guest limits.

When Linux exposes [pressure stall information](https://docs.kernel.org/accounting/psi.html), Kithrail checks ten-second averages for the host and service hierarchy. The preview pauses at 10% of time with some tasks stalled on memory or 1% with all runnable work stalled. These are Kithrail thresholds. It waits at least 15 quiet seconds before trying again. The dashboard reports the highest readings across the sampled scopes. Service names and cgroup paths stay out of the status report.

The optional `host/kithraild.service` is a user unit. It assumes this installation prefix. For a headless account with no Secret Service, use a dedicated private directory and a separate recovery file. Initializing creates a new key if one is missing on a new profile. A key file contains the full device secret. Keep it owner-only and preferably on a separate encrypted volume. Set the same `KITHRAIL_HOME` and `KITHRAIL_KEY_FILE` paths for the service and CLI if you use this mode. API and publishing credentials still require a working OS credential store.

```sh
export KITHRAIL_HOME="$HOME/.local/share/kithrail"
export KITHRAIL_KEY_FILE="$HOME/.config/kithrail/device.key"
mkdir -p -m 700 "$HOME/.config/kithrail"
kithraild init
kithraild serve --offline
```

### Run a private headless user service

The foreground example above starts offline. Record the device ID locally with `kithraild identity` from another terminal using the same environment. Wait for the node to be idle, run `kithraild shutdown` and wait for it to exit before switching to a managed service.

The supplied user unit starts direct connections by default. Your shell exports do not configure the user service. For the profile and key paths above, install the reviewed `host/kithraild.service` as `~/.config/systemd/user/kithraild.service` under the ordinary node account. Keep existing custom settings if the unit is already installed. Run `systemctl --user daemon-reload` followed by `systemctl --user edit kithraild.service` and add this override **before** starting the unit. Use the same actual paths as your CLI, including the installation prefix. The `%h` specifier means this account’s home directory.

```ini
[Service]
Environment="KITHRAIL_HOME=%h/.local/share/kithrail"
Environment="KITHRAIL_KEY_FILE=%h/.config/kithrail/device.key"
ExecStart=
ExecStart=%h/.local/opt/kithrail/bin/kithraild serve --offline
```

Keep key material and credentials out of the unit, environment and logs. Only the key file path belongs here. Confirm the key file already exists, belongs to this account and has mode `0600`. With the original CLI exports still set, run the following as the node user.

```sh
systemctl --user daemon-reload
systemctl --user start kithraild.service
kithraild identity
kithraild status
```

Wait for startup, compare the full device ID and check that `network` is `false`. On a mismatch stop with `systemctl --user stop kithraild.service` and verify the paths and override. Only after these checks, use `systemctl --user enable kithraild.service` if you want startup at login. Recheck the ID and peer mode after a fresh login with the same CLI exports. The offline setting covers peer transport. Keep provider and download grants off for a disconnected profile.

## Connect a second device

For local rehearsals only, `kithraild serve --loopback` binds a single IPv4 loopback socket and accepts only loopback contacts. It uses a distinct saved port from a standard launch. It cannot connect to other computers or a relay. After a shutdown or interruption, repeat the same `--loopback` command before selecting **Reconnect**. This setting limits peer traffic. Keep provider and other network grants disabled in a test profile. To disable peer traffic altogether, use `--offline`.

1. On the new device, choose **Device identity** and copy its public identity. Verify its full ID directly with the owner.
2. On the owner's device, select the project on **Organization** and choose **Invite**. Paste the public identity and grant only the needed role. Invitation lifetime and membership expiration are independent. The trust checkbox allows independent evidence from this device.
3. Give the intended recipient the invitation privately. Verify the owner's full ID over a separate trusted channel. Select **Join project** on the new device and enter both values.
4. If direct connectivity changes, exchange a fresh connection ticket between already enrolled peers. Use **Pair a peer** or `kithraild ticket PROJECT` and `kithraild pair TICKET`. A ticket includes network addresses. Keep it private. Pairing grants no membership.
5. Check the project, policy revision and synchronization state. To give every project member the selected committed files, use **Projects → Share inputs** after reviewing the selection. A recipient can choose a shared snapshot or bind its own pinned checkout. Projects requiring Git provenance need local checkouts for full verification. Each device approves its own models, checks and resource limits.

A membership or authority change rotates project keys and can invalidate in-progress reviews. When the owner leaves the old gossip topic, a connected neighbor checks for a signed policy update. The disconnect alone changes no permissions. Periodic reconciliation still covers missed notifications. Share data only with machines whose administrators you trust. A pause or revocation cannot instantaneously reach a partitioned device. See [security boundaries](security.md).

Check **Resources → Peer status** if a device appears to be behind. The time under its name is the last successful sync across this computer’s projects. Select the affected project to see pulls taking two seconds or longer, recovered exchanges since the daemon started and any artifact transfer limits. A slow check can still be in progress while another project shows the device online. Enrolled peers compare signed inventories on startup and every 15 seconds even if gossip is unavailable. A notification can prompt an earlier comparison.

If a connection stalls during the initial handshake or makes no progress for five seconds during the inventory, record or notification exchange, Kithrail rechecks membership and tries one fresh connection. Data arriving in small chunks refreshes that timer. Both attempts share the same 60-second deadline. A rejection ends the exchange. The recovery counter increases only when the second pull succeeds. An interrupted artifact waits for the next sync and a fresh check of the transfer limits.

### Headless enrollment

With the service running on each node, use `kithraild identity` on the new computer. Give this public JSON to the owner. Verify its full device ID and the owner's ID separately. On the owner, choose the least privilege needed. The following example grants a trusted execution node 30 days of access. It reads the public identity from standard input and sends the invitation to a new private file.

```sh
umask 077
(set -C && kithraild invite "$PROJECT" --recipient "$PEER_ID" --role executor --trusted --days 30 --hours 24 < "$IDENTITY_JSON" > "$INVITATION_JSON")
```

Transfer that invitation privately. On the recipient, use the verified owner ID. Inspect the project once synchronization brings in its metadata. The `scope` command reports the current `spec_hash`, approved project inputs, permissions, worker access and limits. Only use the hash after reading the entire specification.

```sh
kithraild join --owner "$OWNER_ID" < "$INVITATION_JSON"
kithraild scope "$PROJECT"
```

To enable validation from a shared snapshot, first inspect the committed file list and every recipient locally. Future members may read this history. The preview in **Projects → Share inputs** lets you search the list. Filters affect the display only. To change the actual selection, edit the project input rules and review local access again.

The headless equivalent uses the preview's `id` as `PREVIEW_ID`. Each page covers up to 64 files. Use `--offset 64` to get the second page if needed. Use `--query PATH` to find a path. The ID covers the whole inventory even on a filtered page. Supplying it to `share` rejects changed inputs or recipients. Omitting it shares the current selection directly.

```sh
kithraild preview-share "$PROJECT"
kithraild share "$PROJECT" --expected "$PREVIEW_ID"
```

The recipient can then run these commands with the inspected **project specification** hash.

```sh
kithraild enroll "$PROJECT" --spec "$SPEC_HASH" --snapshot --validate
kithraild baseline "$PROJECT"
kithraild scope "$PROJECT"
```

For projects requiring local Git metadata, replace `--snapshot` with one `--checkout "repository-name=/absolute/path"` per pinned repository. For document-only projects omit both. To add models, repeat the intended input and validation switches plus `--team` for the current recommendation or repeat `--worker MODEL` for exact models. Inspect `local_team` in the scope response before confirming. Missing weights require an explicit `--download-mib` allowance. Give the selected models `--discover` only if they may propose project improvements. [Background model comparisons](models.md#background-discovery) have separate consent and transfer limits.

Enabling a model or validation enables local contributions on the node. For dedicated hardware without an idle reading, explicitly add `--while-active` when enrolling models or validation. This allows local generation and automatic VM work during use for **all projects** on that node. To return to waiting, repeat the enrollment with `--wait-for-idle` instead. Environment-only enrollment without an activity flag preserves the current policy. Model enrollment without an activity flag restores the ten-minute wait if the threshold is zero. A separate Linux headless override takes priority. Check `kithraild settings` before authorizing other work. Use `kithraild stop` for an immediate local stop, `kithraild detach "$PROJECT"` to remove local execution grants and `kithraild revoke "$PROJECT" --device "$PEER_ID"` on the owner to revoke membership.

### When background work runs

For a separate local farming scheduler, see [private scheduler setup and optional background delivery](kithrail/CORE.md#keep-a-private-inbox-active-after-closing-the-dashboard). Normal project queues continue without a scheduler or wallet.

By default, local inference and automatically scheduled guest work on an interactive computer wait for ten minutes without input on AC power. A guest uses local CPU, memory and disk even when its provider runs remotely. The same rule covers an automatic validator with no model installed. When activity resumes, Kithrail stops starting those jobs and requests cancellation of active ones. An interrupted validation cannot issue a partial approval. Its candidate stays available for fresh checks. Work sent to an external provider before cancellation may still use allowance. The ledger keeps uncertain charges reserved.

**Resources → Local activity** shows the remaining wait. An unavailable idle reading keeps the gate closed. With AC required, **Waiting for a power reading** means the node cannot confirm the power source. **AC power required** means the system reported battery use. On macOS, the node checks a fresh IOKit reading at each sample. An unknown or UPS source cannot confirm AC power.

In **Control center → Edit limits**, use **Idle threshold** to set seconds without input. Zero permits automatic work during use. On a dedicated Linux machine the **Headless server** override disables the idle check entirely. The remaining power, thermal, memory, CPU and storage rules still apply. The CLI’s `scope` response includes `idle_seconds`, `headless`, `automatic_guest_blocked` and `local_inference_blocked`.

Baseline checks and installation diagnostics are explicit requests and can start immediately. Large builds and VM checks may affect games and calls. Wait for a quiet time to start them. Synchronization and authorized Git publication can continue independently of the idle timer. For an immediate local halt, choose **Stop local**. This leaves synchronization available.

### Active agents per provider

Choose **Workforce → Agent limits** or **Control center → Edit limits**. Set **Concurrent jobs** for this computer, then set a maximum for Codex, Claude, Cursor and local models. The device total and local models accept 1 through 16. Each hosted provider accepts 0 through 16. A new device starts at one job and one active agent per provider. An upgrade preserves the existing device total and starts each provider at one.

Set a hosted provider to **0** to pause new jobs across all its accounts and projects on this computer. This also holds new profile requests, including foreground introductions. Existing jobs can finish and may use more calls under their original limits. Quota checks and account history remain available. Other providers and local models can still accept work within their own permissions. Restore a positive limit when ready. This keeps enrolled identities and leaves the account allowance unchanged. **Withdraw account access** permanently retires that account’s agents on this computer, including unassigned agents.

For example, set the total to three, Codex to two and Claude to one. Ten connected Codex models can take turns in those two slots while a Claude agent uses the third. If a validator occupies a slot, only two agent jobs can run until it finishes. These are ceilings. Idle slots remain available to eligible work from other providers, subject to their own ceilings.

- All projects and accounts using a provider on this computer share its limit. Other computers have their own settings. Introductions, planning, implementation, assistance and independent reviews each occupy a slot for the duration of the job. A model handles one job at a time.
- Waiting models keep their identities, project access and account grants. An idle agent, a status check or a provider-free validator consumes no provider slot. Account holds, review independence, memory, power and project rules still apply. Metered requests may need to wait for an earlier charge to settle.
- Changing only these limits lets running jobs finish. Lowering a limit stops new starts until the number of active jobs falls below the new maximum. Choose **Stop local work** for immediate interruption.
- Several local models can require significantly more memory. When multiple CPU models can run together, Kithrail divides available CPU threads between them before loading weights. The live pressure checks can still interrupt and retry work. A worker never receives more threads than its configured limit.

If fewer agents are running than expected, open **Intelligence → Why work is waiting here** or select a waiting task. The dashboard checks the device and provider limits, then checks the space available for the model and its private VM. A busy agent can become available when work in another project finishes. Validation and review show their own reasons in **Reviews**.

For example, with 8,165 MiB free, a 1,024 MiB reserve and a reviewer holding 6,144 MiB, only 997 MiB remains for a second job. A writer that needs 2,560 MiB waits for capacity. Its saved draft and place in the queue survive the wait. Raising the agent limit alone cannot supply the missing memory.

For a headless node, read the current settings or change just the limits you name.

```sh
kithraild concurrency
kithraild concurrency --total 3 --codex 2 --claude 1 --cursor 1 --local 1
```

To pause just Codex, use `kithraild concurrency --codex 0`. Read `kithraild concurrency` to verify the change. Use **Stop local** if you need to interrupt all agent jobs on the device.

To fill missing scores on connected local models, set an optional [automatic test limit](models.md#fill-missing-scores-during-spare-time) with `kithraild concurrency --idle-benchmarks 1`. The default is zero. This example permits one suite to start in a rolling 24-hour window across all projects on this computer.

These commands leave contribution permissions, account budgets and local grants unchanged. In the settings file, the device total is `contribution.slots` and provider limits are in `contribution.provider_slots`.

## Run a project

A project is a versioned specification of allowed providers, pinned repositories and branches, readable paths, writable and generated paths, tools, dependencies, resource requirements and mandatory checks. Use **Create project** or `kithraild create --spec FILE`. Project names and visions can also be used for document projects. Review any model-facing instructions as carefully as source files.

- For a single checkout, **Preview file access** inspects pinned Git metadata on this device. Search the list or filter to **Writable files only**. **Protect** keeps a selected file readable and blocks proposed edits to it. The guest also monitors that file during validation. This requires a current image. Existing reports for a project with explicit protected paths must come from a guest that supports monitoring. The original example from 0.1.0 retains its original settings. Newly created examples monitor `check_boarding.py`. Use **Excluded and read-only paths** for folders. Enter literal paths relative to the checkout, one per line. Check the selected commit for misspellings if the preview reports a missing exception. Excluded contents stay outside the source view. Project members can see the configured path rules and commands. Never enter a secret in a path or command.
- The preview counts existing files. A writable directory can allow new files as well. Refresh the preview after changing the selection. The daemon checks the preview against the pinned tree and project settings before saving a reviewed import. **Clear preview** returns to the ordinary import form. Importing never publishes a snapshot or turns on a provider.
- Work against committed Git objects. Missing inputs, unsupported symlinks, submodules, missing dependency locks and unapproved generated files need explicit resolution. Dirty working-tree files stay outside the snapshot.
- **Projects → Environment** compares the project’s architecture, exact guest tool versions and required limits with this device. **Review guest limits** opens the device-wide settings. Importing a project leaves those settings unchanged. Agents can still plan, classify and assist on a computer that cannot run the checks.
- A completed baseline with a failed check offers **Draft objective** under the check output. Review the check name and pinned revision and add a short description of the expected behavior. The project receives the edited objective, its priority and any goal settings. Do not paste private logs. A new run, a project update or permission changes can invalidate the draft. Copy any edits and reopen the current check in that case. A stopped run must be repeated before you can draft from it.
- Start with **Environment** to grant a VM and source access. During validation the dashboard shows the current check number and total, including when a long test is still running. The **Run baseline checks** action executes all required checks against the selected commits in a disposable VM. Check logs for failed imports, unsupported commands or absent files. No local model is needed.
- Each guest command can retain up to 192 KiB each for standard output and standard error. An oversized stream preserves the beginning and the end for diagnosis. A failed read or truncation blocks acceptance even if the process exited successfully. Use a quieter test reporter that preserves failures if a suite exceeds the limit.
- **Local baseline** saves one diagnostic transcript per project in the encrypted profile. Each completed check keeps up to 4 KiB of diagnostic text. When the combined output exceeds that limit, Kithrail keeps the end of both standard output and standard error and marks omitted text. A short stream leaves more room for the other one. These previews have no effect on comparisons against required output. The VM file meter includes setup transfers, source reads, offline packages and captures charged to that session. The source counter covers project inputs only. Repeated reads can exceed the snapshot size. The meter updates between steps. A sudden loss of power can leave it behind actual usage.
- After an interruption, review **Incomplete**, the last recorded step and the completed checks. No partial run can approve a change or count as a completed baseline comparison. Starting a new baseline replaces the transcript and repeats every command in a fresh VM. Checkpoint data stays local and is included in encrypted profile backups.
- For Rust, select each Cargo lock by its repository-relative identifier including the repository name. Use the generated plan ID for an exact, bounded download. The guest sees an offline registry. A changed lock requires a new plan. Private registry or Git dependencies require a reviewed compatible environment.
- Models can take eligible work within the approved project, subject to execution, data, billing and reviewer restrictions. Performance affects ranking. A lone author cannot finish independent review. Routine changes need two approvals. A split vote needs a third reviewer. High-risk work needs three independent reviewers across multiple families. Use [team recommendations](models.md#find-models-for-my-team) to complement your peers.
- In **Memory → Source code**, enter a name or a few words and choose **Find definitions**. The local lexical index uses committed inputs. Queries and results stay out of replicated memory. Computers with a complete, authorized shared snapshot can search it even with contribution disabled. Reading a local checkout requires explicit enrollment for that checkout. The index recognizes common declarations, including Rust, GDScript, Python and TypeScript. Agents use the same locations to find relevant code. Exact file reads and the separate search tool remain available when an index misses a definition.
- An index can scan up to 8,192 source files, 96 MiB of source text and 80,000 declarations. It skips individual files larger than 2 MiB and deduplicates identical sources. Source paths take priority over generated copies. The daemon caches only one index in memory and checks the approved manifest, content hashes and project epoch before reuse.
- The guest uses a read-only source layer for snapshots with at least 512 files or 8 MiB of input, up to 100,000 files. Unchanged data is requested on demand and stays private to the VM. The transfer allowance covers source blocks as they arrive, other seeded content and files retrieved from the guest. A second fetch of an evicted block consumes more allowance. The guest cannot fetch files outside the approved snapshot. See **Projects** after a baseline run for the number of files and source bytes transferred. Small snapshots and earlier guest releases copy all selected files into a private guest disk.
- An authorized contributor can preview a proposed patch in **Reviews** without running any jobs. After integration, choose **View original** to compare the proposal with its original base. Kithrail follows the signed publication history and refuses to guess if a base is unavailable. Source inspection does not grant new execution rights. Small UTF-8 changes render in memory in Rust. Binary changes, very large edits and complex comparisons require Git on that computer. An exported patch is plaintext.
- For a narrow local edit, include the repository-relative filename and the exact function name in the objective. The editor can isolate a single unambiguous definition with a one-line signature in a source file up to 512 KiB. It preserves bytes outside the selected function. More complex edits use scoped search, read, replacement and staging operations. The last authorized turn permits a submission or assistance request.
- Use **Task board** to see blockers and change requests. Use **Revise** on an objective to invalidate old assumptions. Use **Communications** to request assistance, record decisions and answer open questions. Inspect actual checks and findings before accepting any change.
- Open **Reviews → Compare with the original**. When the node is idle, use **Check original inputs** to run the same required checks on the pinned commits. Expand a check to inspect its original log. A test that already passed can still be a useful regression guard. Require a case that actually exercises the change. The local comparison is shown only for the same project inputs and policy revision. It never supplies an approval.
- When working in proposal mode, inspect and export the patch. Use your authorized review and commit process. Kithrail can reconcile an exact, already committed result on the designated publisher. It rejects unrelated differences. Peers can advance through verified receipts from an older approved base. Refresh the shared snapshot when a new base is needed.

```sh
kithraild dependencies inspect PROJECT
kithraild dependencies inspect PROJECT repo/Cargo.lock
kithraild dependencies prepare PROJECT repo/Cargo.lock --id PLAN --quota-mib 128
kithraild baseline PROJECT
kithraild symbols PROJECT "travel time"
kithraild objective PROJECT "Implement the approved change and exercise the regression test"
kithraild patch PROJECT CANDIDATE repo "$HOME/review.patch"
```

For a document project, a local team uses the larger Qwen3 4B planner when installed and the device has enough memory, including guest and host reserves. The small classifier is preferred for simple requests and explicit outlines. Specify independent sections and what the combined result should include. Inspect important details before relying on the result. Even a reviewed draft can contain mistakes.

`kithraild document PROJECT CANDIDATE "$HOME/result.txt"` exports only the currently accepted text. Reopening a prerequisite invalidates affected results. The original evidence stays in history. For the bundled Valley Express exercise, create a private project with `kithraild example`. Once reviewed, use `kithraild finish-example PROJECT CANDIDATE "$HOME/Valley Express.bundle"` to save both revisions as an offline Git bundle. This command is restricted to the exact two-file built-in example and records completion only after saving. Like all file exports, it requires a new output path.

The daemon exposes a private JSON protocol to the dashboard and `kithraild request`. Typed command definitions live in `crates/runtime/src/control.rs` in the source tree. Use `kithraild settings` to inspect local grants and `kithraild configure FILE` to replace the full settings after review. These settings are privileged. Never pass a configuration or command copied from a project, chat or model output without verifying every field.

### Check local team coverage

Expand **Organization → Local team coverage** to compare your projects. Select **Review setup** on the current project or **Open project** on another. A project outside this computer’s focus can keep its enrolled workers, but the scheduler skips new starts there. The project and active work remain visible.

For routine requests, look for a planner, a general author and two independent reviewers. An agent can plan and write the same change. Its review access only counts for changes by other authors. The count shows the fewest reviewers left after any one general author takes the work. Document projects count drafting as authorship. A domain specialist can still bid on a matching task. Trusted peers may fill gaps.

The dashboard counts current registrations against this computer’s grants, the project’s provider and weight license rules, and the allowance available for a single request. It lists workers awaiting registration, blocked by policy, out of allowance or waiting to retry. If a reserve is available, the second row shows the team for human requests and critical work. Looking at these counts makes no reservation. Workers on the same account draw from one ledger.

Check **Setup guide** for the project environment and candidate validation. **Routine work covered** describes this computer’s eligible agents. Power, inactivity, guest resources, toolchains, architecture, input availability, co-authors and reviewer disagreement can affect actual work. High-risk changes require three reviewers across at least two model families and validation on another trusted device. A text-only approval of a visual check needs separate signed inspection. Publication requires its own authorization.

On a headless node, inspect `projects[].coverage` in `kithraild status`. The `general` and `directed` rows give capability counts without and with the urgent reserve. Account balances and retry state stay local.

### Queue work across projects

Open **Organization** or **Task board** for the intended project. Choose **New objective**, check **Share with**, describe an outcome and select a priority. **Submit and add another** saves one objective and opens a blank form for the same project. The priority resets to the default for your role. A rejected submission keeps the text editable. Use **Submit objective** for the last item, or close the empty form. From a failed check use **Draft objective** to preserve its specific baseline reference.

You can submit more work while earlier tasks run. To change the direction of an existing objective, choose **Revise**. Changing projects in the dashboard does not stop background work on the others.

Connecting a new project's inputs keeps existing jobs running when their permissions, models, billing and device settings stay the same. Assign workers separately. Adding workers to one enrolled project can leave unrelated calls running on unchanged models and accounts. Sharing a worker with another project replaces its connection and can interrupt its current call. Changes to existing checkouts, permissions, billing or device limits can also interrupt work. Check **Resources → Account allowances** for any unconfirmed usage.

Use **Organization → Project focus** to [balance projects and work queues](focus.md). By default eligible critical work goes first. Dynamic focus weighs waiting requests against active agents across projects, then within each project’s queues. Set a fixed project split with **Weighted** or reserve a computer for one project with **Full focus**. These preferences apply to new starts on this device. Changing focus leaves running work alone.

A paused project or one missing an independent reviewer can wait while another project moves forward. A new objective grants no permissions and does not enable contributions. If nothing is running, check **Resources** for the idle timer, machine limits and remaining allowances. Then check the selected project's input access, eligible roles and review requirements.

### When a request needs a revision

The **Task board** keeps the original request and explains what stopped planning. Choose **Revise request** to edit it. Keep a copy of any steps you want to submit separately. A maintainer can also use **Define tasks** to supply a valid plan. Other eligible work can proceed while the request waits. Restarting a peer does not clear a problem in the signed revision.

Automatic planning checks these limits before requesting a model turn.

- Split outlines longer than 128 distinct tasks. Give each task a short, unique title. Plan titles have a 4,096-byte limit and must remain distinct after shortening and case comparison.
- Each task can contain 32 acceptance criteria of up to 2,048 UTF-8 bytes each. Leave room for the requested outcome, a required project check when applicable, and a numeric goal when specified. A task with all three can take 29 more criteria.
- A signed plan must fit in one 768 KiB record. Repeating the same checklist on many tasks can exhaust the limit. Automatic planning also reserves space for peer history. Group related checks and split large objectives when prompted.

For a direct request, put separate deliverables on separate lines. Use **Then** to mark a step that needs the previous group to finish. Put explicit checks under **Acceptance criteria**. A proposed plan must preserve the prerequisites and checks. If Kithrail cannot verify that structure, it uses the outline. For one matching deliverable it can use a signed project template, adding your checks to each final result. Separate requested steps take precedence over a template prefix. Imported issues retain their full descriptions without turning pasted logs or reproduction steps into assignments.

When a planning request exceeds a model's context window, Kithrail prefers another eligible planner. A small local model may still classify a short request. Otherwise the existing rules can plan the objective without a generation charge. The context estimate allows room for the entire response and can be conservative. Provider restrictions, account availability and the guest requirement still apply.

After a project edit, check any existing numeric goal against the current command. If the project has no repositories left, restore the repository and its checks to keep the goal. To switch to documents, open the revision, inspect the old target and confirm **Remove the repository goal for this revision**. This also stops continuation from repository drafts. Cancel to keep the existing revision. If someone changes the project while the form is open, reopen it before saving.

### Continue work across sessions

On a repository project, choose **New objective** and leave **Continue from saved drafts** selected. Kithrail keeps the work in the project's encrypted history. The next agent can use a different authorized provider or computer. It receives the current project inputs, task criteria, relevant decisions, saved edits and remaining work. Credentials and provider conversations stay on the contributing node.

A general editing agent with new, validated source edits can use its last turn to save a specific next step. The daemon closes the VM, releases the worker slot and offers the task to eligible agents. A returning contributor receives a 4% score increase for a local or included route. Capacity, project focus, account limits and idle rules still apply. Each new call needs its own reservation under the provider's rules.

- **Ready to resume** means this computer has an eligible bid and the saved inputs. Open the task to see the next step. If the encrypted data is still arriving, the node waits.
- **Ready to correct** means the proposed change failed a check or review. The next agent can edit the prior source proposal with the recorded diagnosis. Generated outputs, validation and reviews must be reproduced. Contributors stay ineligible to approve their work.
- Each task round allows three work attempts. A voluntary continuation, failed attempt or rejected proposal uses one. A pause for activity or a refused allowance reservation preserves saved work without consuming a retry. Repeating an unchanged draft cannot earn a continuation. After the limit, an answer from a maintainer opens a new round. Other eligible work can continue.
- When a teammate publishes first, a routine draft without project tools can follow a continuous chain of signed integrations. Only edits against the same file content and executable mode carry over. A file created by another change also counts as a conflict. The agent must revisit conflicts on the current inputs. A changed project grant, task revision or policy blocks transfer of the old draft.

Turn off **Continue from saved drafts** or add `--no-continuation` to the objective command to disable voluntary handoffs and automatic reuse of rejected source edits. Recovery from interruptions and the usual correction queue still apply. A numeric requirement works with either setting. Document projects use their normal drafting and review process.

### Give an objective a measurable goal

Use a trusted, required check that prints one decimal number to standard output, such as search latency in milliseconds. Run a baseline first. Protect the benchmark and its input data with **Read-only exceptions** or exclude them from writable paths. A measurement is only as meaningful as its method and test coverage.

In **New objective → Measure the combined result**, choose the check, inspect its command, select **At most** or **At least**, and enter a threshold in the check's units. The CLI accepts the same choices. For a project with a check named `search-p95-ms`, run

```sh
kithraild objective "$PROJECT" "Keep search results identical and reduce lookup time" \
  --goal-check search-p95-ms --at-most 120
```

For a higher-is-better metric use `--at-least`. Both comparisons include equality. Use up to 18 whole digits and nine fractional digits with an optional minus sign. The daemon compares decimals exactly. Put diagnostics on standard error. Labels, multiple readings, exponent notation, truncated output, failed commands and non-finite values block a pass. Checks with fixed expected output or visual capture have their own acceptance rules and cannot provide this measurement.

Each task still needs all normal checks and approvals. Earlier tasks can land independently. The numeric bound applies to the last change on top of the accepted inputs for this objective revision. In proposal mode, record each verified commit for the next task to use. A successful process exit with a missed target sends the actual reading to the correction queue. Every independent rerun must also meet the target. Open **Organization** or filter the **Task board** by objective. Select **Validation** or a reviewer’s name to inspect each recorded run.

Use **Revise** to change the goal. To enable continuation on an older objective, filter the **Task board** by objective and choose **Revise objective**. Saving starts a new revision and supersedes work in progress. If its command changes, a sibling task is cancelled or a project edit breaks the chain of accepted inputs, review the new settings before continuing. Accepted repository changes stay in place. A goal adds no publication permission, provider capacity or spending authority.

### Check the result of a command

For a command with predictable output, choose **Create project → Git checkout → Require exact output**. Paste the complete result you expect in **Expected standard output**. Include spaces and line breaks. The project shares the expected result with its members. Keep secrets out of it.

Upgrade all participating peers to 0.1.1 before sharing an output requirement. Older peers reject this field. Existing commands keep their previous behavior when the option is off.

For an imported ProjectSpec, put `expected_stdout` on a nonvisual entry in `checks`. For example, a pinned test driver could exercise empty seats, closed doors and a valid boarding request.

```json
{
  "name": "boarding",
  "repo": "game",
  "argv": ["python3", "-B", "check_boarding.py"],
  "expected_stdout": "False\nFalse\nTrue"
}
```

The verifier checks the captured stream outside the guest. A successful process must produce the required result on standard output. Standard error cannot supply a missing answer. CRLF and LF are equivalent and one final newline is optional. All other whitespace counts. Use nonblank text up to 4,096 UTF-8 bytes. Tabs and line breaks are the only permitted control characters. The Unicode replacement character is reserved for invalid input. Truncated results and failed commands always fail.

Open **Projects → Run baseline checks** to try the command on the original revision. A mismatch gives the line and column of the first difference even when the command returned zero. A changed expectation invalidates previous results. Kithrail repeats the comparison for the candidate, independent reruns and final publication. Use a separate check for screenshots.

Keep test drivers protected and include independent examples. A program that knows the expected output can print it without doing the work. This comparison helps catch accidental regressions and misleading summaries. It cannot prove that a test exercises the intended code.

### Capture a specific scene

Use this for an application with its own splash or loading screen. In **Import ProjectSpec**, request the `display` toolchain `xvfb-software` and include a check like this one.

```json
{
  "name": "menu",
  "repo": "game",
  "argv": ["python3", "-u", "show_menu.py"],
  "visual": true,
  "capture_after_stdout": "Menu ready"
}
```

Have the application print and flush that exact line after rendering the intended scene. Leave the window open. The guest waits for a complete LF or CRLF line on standard output. Use 1 to 160 printable ASCII characters without leading or trailing spaces. Only a visual check can set this option. A partial line, a message on standard error or extra text on the same line does not trigger a capture.

The guest then waits three seconds for a stable window and checks the displayed pixels before capturing the private screen. The ordinary task deadline and cancellation still apply. The guest waits up to 30 minutes for the line and up to 90 seconds for a painted window. A closed application, truncated output or missing image fails the check. You can omit the line setting for a generic window capture.

Use 0.1.2 or later on every peer before sharing a project with this setting. Refresh the guest image on each validator. An older guest is ineligible. Existing recipes keep their original meaning. Inspect the image and run separate gameplay or behavior checks. The application controls when it prints the line and can misrepresent its state.

### Follow decisions across revisions

Use **Communications → Record decision** in a task, an assistance thread or a review. The form includes the task ID and, for a review, the candidate ID. Remove any link that does not apply. Explain the reasoning and scope, include rejected alternatives and add the hashes of relevant evidence. Only record material that everyone with project access may read.

In **Memory**, enter a search term. Choose **Decisions only** to exclude discussions and task titles. Open a result to inspect linked work. A **Provisional** decision linked to a candidate stays out of agent guidance until integration. **Historical** decisions remain searchable after competing plans are reconciled, objectives change, tasks are cancelled or a linked change fails, becomes stale or reopens. Agents omit those decisions from current guidance. For a new conclusion, record another decision on the current task.

Search matches the title and body using the words you enter. Use project terms and identifiers in the decision itself. If a query misses a relevant decision, try its exact title or a filename used in the discussion. [The measured example](verification.md#decision-search-baseline) shows how much the wording matters.

The author stores each generated plan and integration with its explanation in one local transaction. Peers can receive the signed records separately. An explanation arriving first waits for its parent. After reconnection, use **Copy digest** to compare each device’s set of decisions.

### Keep a signed contribution record

Use `kithraild contribution list PROJECT` to find candidates and check whether their proof files are present locally. The [receipt guide](contributions.md) covers private export, offline verification and comparing a historical result with the current project. These commands require no wallet or settlement service.

### Read performance history

In **Intelligence**, first-pass acceptance counts integrated work with no recorded failed attempt, rejected candidate or reopened result on that task. A parallel submission on a peer with a different clock does not by itself count as a correction. Earlier conclusive failures still contribute to performance history after a project update. Unfinished or superseded attempts without an evaluation do not. Reviewer accuracy compares votes on integrated changes with subsequent reopenings, so it can change as defects are discovered. Treat these figures as estimates based on the outcomes the team actually observed.

### Test a local reviewer

On a trusted computer with an assigned local reviewer and contributions enabled, open **Intelligence → Local benchmarks**. Wait until the machine is free and select **Test review accuracy**. The worker evaluates seven short functions with the same review prompt, citation requirement and response checks used for code review. No submitted change or organization data goes to the model. Allow several minutes. The device limits, project pause and local stop apply. A completed run replaces the previous result on this node. An interrupted test preserves the last complete result.

Check **Flawed changes approved** first. Use [Test conditions](models.md#check-a-local-benchmark) to inspect the exact model and test suite. The four faulty samples cover boundaries, missing requirements and a reversed condition. An incorrect approval is a warning even if the standard four-question benchmark passed. Open **Inspect sample decisions** for expected and observed decisions, the edited line and the reviewer's explanation. An incomplete answer or missing citation scores no credit. If the displayed output limit is small, check for truncated responses. This small diagnostic imposes no publication policy, changes no reviewer weights and issues no approvals. It cannot predict reliability on a different project.

For the first real task, add executable checks for the exact boundary, nearby values, failure paths and each condition separately. Make those checks mandatory in the project. Keep it in proposal mode and inspect the change, especially when reviewers share a model family.

### Check what a job has reserved

In **Resources**, each automatic job shows its reserved memory and, when it needs a guest, its writable disk allowance. The scheduler sets those amounts aside before it starts the worker. For a job using both local inference and a VM, the memory figure includes both. A cloud provider can still require a local VM. Connecting a model alone takes no guest disk.

The numbers are scheduling estimates. The operating system can report much lower actual use during startup or while a sparse disk is mostly empty. A second job must fit both the current free capacity above your configured minimums and the unassigned portion of the budget. This keeps two simultaneous starts from spending the same capacity. The hold lasts through worker cleanup, including cancellation or interruption. Outside programs can still consume memory or disk. The daemon continues to monitor the device. Manual baseline checks and benchmarks run separately from automatic work.

### Declare guest requirements

Use `min_disk_mib` for writable guest storage. A project can also specify minimum CPU cores, memory, process count, runtime and file transfers. For example, the following fields in a ProjectSpec require four cores, 8 GiB of RAM, 12 GiB of writable disk and 4 GiB of transfers.

```json
{
  "min_disk_mib": 12288,
  "guest_requirements": {
    "cores": 4,
    "memory_mib": 8192,
    "pids": 256,
    "seconds": 1800,
    "transfer_mib": 4096
  }
}
```

Omit a field or use zero to leave it unspecified. Upgrade all peers to 0.1.1 or later before sharing a project with `guest_requirements`. Older peers cannot read that field. Existing signed records without these requirements retain their original representation. The actual free space, memory reserve, image integrity and project permissions still matter at execution time. Guest file transfers count repeated reads of on-demand sources. Peer synchronization has its own allowance.

During a job, **Resources** shows the current VM’s file transfer total and the number of distinct source files read on demand. **Projects → Local baseline** updates the live meter for a baseline run. These values cover the VM's shared file allowance, including repeated source reads, files copied in and results brought back. A long build may read no more files for a while. The meter is independent of CPU activity. Closing or losing the VM leaves only the last saved checkpoint in the baseline transcript.

### Monitor a shared snapshot

Under **Resources → Peer status**, a pending artifact count means that the signed records can arrive ahead of their files. Open **Edit limits → Storage and peer transfers** to review the cache and per-sync allowances. Set the transfer limit to zero to pause artifact downloads. Records still synchronize. A full 8 MiB source chunk has encryption overhead, so allow at least 9 MiB per sync to receive it. Transfers can span multiple rounds and reuse completed chunks after a restart. When a device-wide limit is set under **Control center → Device budgets**, check Peer status for the largest pending file. A file larger than that limit cannot fit in any minute. If the file fits and other transfers temporarily filled the allowance, Kithrail retries as charges leave the rolling 60-second window. Incoming and outgoing records and files share this allowance. Transport overhead, model downloads and provider connections are outside the peer payload meter.

The encrypted database and the guest disk may be on separate volumes. **Keep free on disk** applies to both. Before storing a new artifact Kithrail checks the remaining cache quota and allows room on the profile volume for the write, database journal and cleanup. If necessary, free space on the affected disk and wait for the next sync. The cache meter reports stored payloads. SQLite can retain pages for reuse after a cancelled transfer. Never remove the database or its journal to reclaim cache space.

## Update a local project

The enrolled owner or publisher can choose **Projects → Compare local commits** for a proposal project backed by local Git checkouts. The comparison reads the existing project branches and lists changes within the approved paths, 64 at a time. Uncommitted files stay private. Kithrail does not fetch, merge or write to the checkout. Each branch must descend from its current pin. Use a new project configuration for a rewritten branch or a change of scope.

If you committed the exact result of a reviewed task, use **Reviews → Check local commits → Record verified commits** to preserve its acceptance and advance the task. Other commits can be brought in together with **Pin local commits**. Confirm only after reviewing every affected repository. If any head changes during review, repeat the comparison.

Pinning changes the project for all peers. It leaves the task open, invalidates obsolete approvals and clears the previous snapshot. Review **Set up environment** again and rerun baseline checks before assigning work. Share a fresh snapshot only after checking its paths. Peers need to authorize the new inputs on their devices.

## Use Kithrail on its own source

For ongoing development, use [Continuous work on Kithrail](continuous-work.md). It covers direct requests, GitHub issue selection, optional improvements from reviewers, the two development scopes and the steps from approved patches to publication.

A Kithrail development project works against a committed Git revision. A running installation has a separate lifecycle. Closing an issue or accepting a patch leaves the daemon, dashboard and next launch unchanged. A folder with no commits needs an owner-approved Git baseline before import.

In **Create project → Import ProjectSpec → Kithrail source**, choose the job. Select the Git checkout, review **Provider permissions** and **Project model licenses**, then choose **Preview commits and access**. The review binds the exact local paths, branches, commits, scope, checks and permissions. If a branch moves, repeat the preview. **Connect project** records the selected commits and local checkout assignments. It grants no validation, model, sharing or publishing permission on this device.

**Read-only checks** runs the [diagnostic tests](../examples/kithrail.json) against three protected Rust files without requiring a registry or a model. Open **Set up environment**, enable validation and select **Run baseline checks**. Uncommitted changes are never included.

From a terminal, the first command returns a preview, including an `expected` value. Inspect the complete response. Repeat the same command with that value to connect. Add `--provider codex`, `--provider claude` or `--provider cursor` to **both** commands only when the project may share context with those services. Each account still needs a separate [local grant](#authorized-providers).

```sh
kithraild connect-project kithrail-checks --checkout "kithrail=$PWD"
kithraild connect-project kithrail-checks --checkout "kithrail=$PWD" --expected "$REVIEWED"
```

Other presets are `kithrail-development`, `kithrail-runtime`, `kithrail-regression`, `kithrail-scheduling`, `game-exports` and `game-pilot`. The [templates](../examples/) use all-zero placeholders so a fresh clone can stand on its own. Kithrail refuses to create a project with missing pins.

To ask the team for a real test proposal, use a **separate project**.

1. Choose **Propose a test** and connect the checkout. In **Set up environment**, enable candidate checks. The [test specification](../examples/kithrail-regression.json) protects the implementation and harness. This exercise requires both protected files to match the supplied example and the requested addition `crates/providers/tests/thread_budget.rs` to be absent.
2. Run the baseline. Expect **missing regression coverage for the thread budget**. If you see another error, check the installed Rust tools, guest image and Git revision.
3. Open the failed check, choose **Draft objective → Use regression objective** and review the [suggested text](../examples/kithrail-regression.txt). It supplies the module path, imports and setup. Kithrail asks the local coder to complete the named test, then submits the entire proposed file to the guest. The shortcut appears only for the original specification before any objective exists. You can also paste the full text, including the fenced starter code.
4. Choose **Submit objective**. Enable **Local team** with validation. On AC power you can opt in to local work while active or let the default idle rule start it. Check that the board shows one task.
5. In **Reviews**, inspect the patch and all three guest reports. The new test should pass on the original module and catch all four regressions. The protected checks change rounding, delay activation by one second, expire a second early and expire a second late. Do not apply a patch to another revision on the strength of these results. If a different task or risk classification appears, review the plan and validation requirements before continuing.

For another new test, explicitly list one missing file as the only writable path and include the exact path in the inputs. Begin the objective with `Create path/to/test.rs.` and name the test function to complete. End the instructions with the words `Start from this template.` followed on the next line by a single fenced Rust code block. Give the function a multiline body and keep `#[test]` directly above it. This helps a small local model preserve the surrounding file. A template can influence a proposal. It never changes the project's access permissions or approval policy.

These templates default to local models. Enabling the team does not authorize a GitHub App, a push or an application update.

### Test core and scheduler together

Choose **Improve scheduling** for the current checkout. Kithrail can propose edits to `crates/scheduler/src/priority.rs`, `crates/scheduler/src/focus.rs` and new integration tests under `crates/scheduler/tests`. The core crate, workspace files, scheduler entry point, internal tests and lockfile remain protected. The [tests-only template](../examples/kithrail-scheduler.json) limits writes to the integration test directory. To import that narrower variant manually, supply the exact commit and branch first.

1. Confirm the committed paths and choose **Connect project**. The guest needs Rust 1.99.1, a C compiler and archiver, Python 3.12.16, two cores, 2,048 MiB of memory, 1,536 MiB of scratch space, 128 MiB of file transfers and 900 seconds. Review limits in **Control center**.
2. In **Projects → Set up environment**, select the checkout and enable validation. No model is required for a baseline.
3. Choose **Prepare Rust dependencies**. Select `kithrail/Cargo.lock` and **Review packages locally**. Review the package count for the selected revision. Inspection uses committed files and sends nothing to the registry. To continue, approve a one-time download on this device. Use a 64 MiB cap. The download includes public package names and versions, index data and compressed archives. Each device preparing this project needs its own approved registry.
4. Select **Run baseline checks**. Inside the VM, a temporary workspace limits Cargo to the two crates. The check verifies the reduced lockfile against the original versions, sources and checksums, then runs the tests with Cargo frozen and offline. The tests cover input validation, signed record compatibility, permission checks, bidding, account pressure and dependency cycles. In **Manage dependencies**, removing the registry clears the local baseline and stops checks for that selection until it is prepared again.

For other workspaces, the optional `cargo_roots` field maps a declared lockfile path to one or more exact local package names. For example, `{"kithrail/Cargo.lock":["kithrail-scheduler"]}` includes the scheduler, the core crate it uses and all their locked transitive dependencies. The registry only needs the external packages. Include each required lock in `dependencies` and in the authorized repository inputs. Select all of those locks during setup. Unspecified locks retain full-lock behavior. Changing the selected packages or lock invalidates the old plan. Kithrail rejects a missing package, ambiguous dependency or unsupported registry. It never runs Cargo against a checkout on the host. A guest command must still select a compatible subset of workspace members.

### Choose another part of Kithrail

To configure another part of Kithrail as a development project, follow these steps.

1. Start in **Projects → Create project → Git checkout**. Pin a small part of the Kithrail source that can be checked independently. Keep the running installation, local profile, credential files, signing material, recovery files, build output and model cache outside the project. Grant only the paths needed for this task.
2. A useful first objective is a regression test for one Rust module. Limit writes to its test file. Protect the implementation and test harness. Run a baseline in the private guest before dispatch. The optional [offline rehearsal](verification.md#self-project-rehearsal) stages its own small repository and guards both files.
3. Choose who can suggest improvements when idle. For an enrolled local-only project, open **Projects → Review local setup**. For a mixed project, open **Projects → Choose models**. If the project only permits hosted providers, use **Projects → View providers**. Both routes to **Workforce** let you review an eligible provider under **Connect provider**. For local models, use **Find models for my team** or **Set up local model**. Enable suggestions for the chosen models during setup. Each project gets one routine suggestion based on its vision or source. By default, a new or revised direction or changed vision creates the next opportunity. A project owner can separately [authorize a limited number of extra suggestions](continuous-work.md#let-agents-suggest-the-next-improvement) following independent adoption. Enrolled workers can automatically start work on a suggestion.
4. Keep publication off while qualifying the project. Inspect the proposal, the named revision, the original test failure and each independent rerun. Keep policy, credential handling, isolation, update logic, spending and signing decisions under separate owner review. Leave those paths outside the writable selection.
5. Build an accepted revision separately. Run the broader release checks and test the candidate package against a disposable profile. Before replacing the running installation, verify a backup and its recovery key and follow [the upgrade procedure](#upgrade-an-existing-node). The running version cannot authorize its own replacement by approving a source patch.

The full workspace depends on platform libraries, guest images, desktop tooling and a separately built inference worker. A passing module test cannot certify a new Kithrail build. The Linux task VM does not acquire Apple virtualization privileges, signing keys, nested KVM or access to its host.

## Authorized providers

### Codex sign-in

Open **Check setup → Installation checks → Provider software** on the contributing Mac or Linux device. Kithrail checks for Codex bundled with ChatGPT or Codex in `/Applications`, then looks for `/opt/homebrew/bin/codex`, `/usr/local/bin/codex` and `/usr/bin/codex` in order. A CLI available only through your shell’s `PATH` can be missing here. This check reports installation only.

On a project that permits Codex, review local access and open **Workforce → Connect provider → Codex**. Select **Check connection and list models** first. If the dedicated Kithrail profile is signed out, choose **Sign in with Codex in your browser**. Check included usage and disable credit fallback and automatic purchases before [assigning models](#project-assignments). If the account cannot enforce subscription-only usage, leave it unassigned.

### Claude Code subscription

Use **Check setup → Installation checks** on a new node, or **Workforce → Connect provider → Claude → Subscription** on a project that permits Claude. Choose **Check subscription** to inspect the dedicated local profile. Choose **Sign in with Claude Code** to open Anthropic’s browser flow. Verify the account and review the permissions on Anthropic’s site. Claude Code receives the callback directly. Kithrail never asks you for a password, verification code, callback URL or session token.

**Connected** means the installed client confirmed a Claude subscription in this profile. Check again to refresh the result. The displayed sign-in expiry, when available, is the latest expected end of the login. It says nothing about remaining usage or when an allowance resets. Signing in creates no agents, assignments or spending grants. On a single-device project owned by this device, select **Check connection and list models** on the Subscription tab. Check your own [plan coverage](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan), disable usage credits and automatic purchases in Claude, then set a shared call limit, expiry and project roles. The CLI cannot verify the usage-credit switch. Keep it disabled for the entire grant. The personal route uses the installed Claude Code client for one restricted, tool-free text response at a time. [Fable models require usage credits on Pro](https://support.claude.com/en/articles/15424964-claude-fable-models-on-your-plan) and stay out of that plan’s catalog. Inviting another project member stops the personal route. The [Messages API](#project-assignments) uses separate credentials and explicit billing authorization.

Install a current [official Claude Code client](https://code.claude.com/docs/en/setup). Kithrail checks the standard user and system CLI locations and supports the signed Claude Desktop client on macOS. The terminal commands use the dashboard’s Kithrail home. Status works offline. Once a profile has a database, start its daemon before changing logins. Withdraw any Claude Code assignment or grant and resolve outstanding calls before switching accounts. Browser sign-in requires a graphical session.

```sh
kithraild claude-code status
kithraild claude-code login
kithraild claude-code logout
```

Use **Cancel sign-in** if the browser cannot finish. Close the pending page and check the subscription again before retrying. **Sign out of Claude Code** clears only this Kithrail profile through Claude Code. If Claude Code reports the wrong account type, sign out here and repeat the browser flow with your subscription. For a Keychain warning, sign out here, unlock the login Keychain and sign in again. See [credential storage](security.md#credentials-and-paid-work).

**Resources → Account allowances** shows the latest Claude Code readings. Five-hour and weekly account windows apply to every model on this device. Weekly Opus and Sonnet readings apply to the named family. Kithrail rounds utilization up to the next whole percent, checks the strictest applicable limit and respects the owner's reserves. A warning without a percentage pauses affected work until a quantified refresh or reset.

When a five-hour or weekly window blocks work without a reset time, the daemon waits at least five minutes before checking the Claude Code catalog. On macOS and Linux this requires an existing personal subscription grant, remaining local capacity and a permitted assignment in an active project you own alone. The daemon skips checks while that account is working or contributions are paused. Each check has a 15-second timeout. Automatic attempts are at least 30 minutes apart, including after a failed check or a restart.

The check sends no user prompt and never signs you in. The same subscriber must report the assigned model and one matching allowed window with a percentage and a valid future reset. Some clients omit this information. Missing or conflicting data keeps the hold. You can also choose **Check connection and list models** manually. A refresh cannot clear overages, settle uncertain calls, extend the grant or add calls to your allowance. Withdrawing a grant retires that account’s current identities. Review that consequence before disconnecting.

The local subscription route only supports the owner's permitted personal use through the installed client. Reports can arrive after dispatch or be absent. A rate signal cannot verify plan coverage, disable an overage feature or enable paid API use. Keep work disabled if the provider cannot enforce your boundary.

### Cursor browser sign-in

Use **Workforce → Connect provider → Cursor** on a permitted project. Install the adapter with `python3 -B scripts/install_cursor.py` as the node owner. Upgrades require a stopped node and the explicit `--upgrade` option. The installer builds and tests the pinned SDK, then moves the previous adapter to a private backup named in its output. To roll back, stop the node, set the new adapter aside, restore the backup directory at `adapters/cursor` and restart the node. Installing the adapter never starts sign-in.

**Check the runtime before signing in.** The installer uses Node.js 22.13 or newer and npm from your shell. A version manager can make those build tests pass while the daemon cannot find Node. In **Setup guide → Installation checks → Provider software** check both the adapter and Node. Alternatively run `kithraild doctor` for the same profile and require `provider_files.cursor_adapter`, `provider_files.node` and `sandbox` to be true. This inventory uses no account. Runtime compatibility is checked separately inside the sandbox.

On macOS and Linux the daemon checks a private Node executable first, then `/usr/bin/node` and `/usr/local/bin/node`. On macOS it also checks the bundled ChatGPT runtime and `/opt/homebrew/bin/node`. If Node is available only on your shell’s `PATH`, install a verified standalone executable at `adapters/cursor-node/bin/node` under the selected Kithrail profile. The `adapters`, `cursor`, `cursor-node` and `bin` directories must be owned by the node user with mode `0700`. Use a regular executable owned by that user with mode `0500` or `0700`, without symlinks or extra hard links. Repeat the inventory check. Leave model assignments and spending disabled until the runtime and account checks pass.

1. Choose a nonsecret account alias. **Check saved Cursor login** reads only the local credential state. It does not validate the key with the provider.
2. Choose 30, 90 or 365 days. **Sign in with Cursor** asks for confirmation in a native dialog before opening the [official browser flow](https://docs.grok.com/build/agents-window/sdk/typescript#cursorauth). Confirm the selected personal account. The SDK creates a separate expiring Kithrail key. Kithrail does not reuse your editor session or save the key in the SDK’s default store. The key goes to the operating system credential store. Browser sign-in grants no model access to a project.
3. Choose **Check connection and list models**. Kithrail compares a private, device-keyed commitment to the SDK’s personal user ID before dispatch. A changed account, missing identity or duplicate subscription alias on this profile blocks included work. Team and service keys without an individual owner cannot enable subscription calls.
4. Check the current [provider plan and eligible models](https://docs.grok.com/build/agents-window/help/account-and-billing/pricing). Disable paid overages and automatic purchases at the provider. Kithrail cannot verify those external settings through the SDK. Leave the account unassigned if coverage is uncertain. **Use included Cursor calls** requires an explicit shared call limit and a grant ending by the key expiry. Browser keys cannot be used for metered calls.

The owner CLI can start the same flow on a machine with a browser. It never prints a login link, key or user ID.

```sh
kithraild cursor-auth status ACCOUNT
kithraild cursor-auth login ACCOUNT --days 90 --create-sdk-key
kithraild account models cursor ACCOUNT
```

The separate `cursor-auth cancel` command stops a pending browser sign-in. If approval might already have completed, check the provider dashboard for an unused key.

**Renewing the same account** is explicit. Pause contributions and reconcile outstanding calls. Choose **Check saved Cursor login → Renew Cursor login**, or use `kithraild cursor-auth renew ACCOUNT --expires-at EXPIRY --days 90 --replace-sdk-key` with the current Unix expiry returned by `status`. A replacement must be for the same enrolled personal user and expire later. Renewal preserves your agents, usage and original grant expiry. Revoke the superseded key in the provider dashboard. A key without an active enrollment can be removed locally before starting a new login.

**Disconnecting or switching owners** is separate. Withdraw the account with `kithraild account withdraw ACCOUNT` only when ready to retire the associated agents. Settle outstanding calls, revoke the provider key and choose **Remove local Cursor login** or run `kithraild cursor-auth forget ACCOUNT --expires-at EXPIRY --confirm-local-only`. Local deletion cannot revoke a key at the provider. Managed removal refuses manually saved keys.

### Profiles before project work

For an enrolled personal project, pause local contributions and finish any active jobs. On a provider with no existing assignment, allowance or unresolved call, preview the missing profiles. The preview checks the live catalog without generating answers. Use `--model MODEL` on both commands to narrow the selection.

```sh
kithraild introduce PROJECT claude
kithraild introduce PROJECT claude --expected PREVIEW_HASH --confirm-included
```

Substitute `codex` for `claude` for an individual Codex plan. Review the provider’s settings and available quota before confirming. Kithrail sends one short character request per selected model and never sends project files in this step. For Codex the provider must confirm ordinary usage immediately before each turn, with more than half of every applicable window free and more than five minutes remaining. Available credits never count as capacity. Both introductions and scheduled work wait when a paid fallback is available. Keep paid overages and automatic purchases disabled. A local check cannot reserve a subscription against simultaneous use elsewhere.

The preview distinguishes existing profiles from encrypted answers awaiting import. A new node imports those answers on startup and checks the device, project scope and membership again. It records the first profile and reported usage once. New profiles alone have no project access. If the request was interrupted after dispatch, Kithrail leaves a private hold and refuses to repeat it. Keep the original profile directory through the update. Pending answers are outside the encrypted database backup until import.

For a pending introduction from an older client, add `--rename-pending` to **both** the preview and confirmation to ask the same model for a fresh first and last name. Each model uses one additional included turn. The separate answer is bound to its original encrypted portrait. It cannot change the model, presentation, appearance, project access or provider. Once both answers are saved, leave them in place for import. No further model call is needed.

Registered agents with complete names keep them. An older agent with only a first name or initials shows **Full name pending**. Its next authorized connection asks for just the two names and preserves its agent ID, experience and portrait. The usual account and resource limits apply. If the answer is incomplete, the agent waits for a full name before taking work. You can also enter a complete name in the character editor.

### Project assignments

Set **Provider permissions** during setup or open **Projects → Environment → Project providers** later. Choices are independent for each project. A later change creates a new specification revision, invalidates earlier evidence and requires a fresh local review. For a mixed team, enable only the services that may receive the selected code and evidence. Then assign models separately on each participating device.

Projects start with local models only. To add an authorized service, open **Workforce → Connect provider** on the contributing computer.

1. Choose the service and check its connection. Listing models queries the account without sending project files or requesting a generation.
2. Leave **All compatible models** selected to create a team, or pick a single model. Expand the list to check the models, which ones need introductions and which already have profiles. Disabled models and models using another account stay out. The device has room for 128 model assignments across providers. An oversized batch cannot partially enroll.
3. Confirm automatic task matching. Existing restricted assignments stay scoped until you explicitly update them. Screenshot access applies only to supported image reviewers on trusted nodes. Review which project data the service can receive and confirm the assignment. If the catalog changes, refresh the list before confirming. Future additions need a new selection.
4. Set [active agent limits](#active-agents-per-provider) and enable contributions when ready. New agents introduce themselves as capacity allows. The first model on an account and models filling a gap can connect immediately. When a model would duplicate existing coverage, ready work gets the next slot first. A missing independent reviewer can still join during a backlog. Introductions use the same allowance as work. Agents waiting for an allowance can finish connecting when capacity returns.

The first authorized connection asks each local or cloud model to choose its own first and last name, presentation and portrait. The introduction includes the provider, model, operating system, processor architecture and a short device hint specific to that provider and model. It omits your hostname, account details, device key and project content.

Kithrail varies the suggested sounds or rhythm and gives cloud models optional initials for inspiration. Small local models get only the sound or rhythm cue because they can copy initials literally. There is no list of preset names. Both parts of the name must be spelled out. Kithrail also varies the order of portrait choices and saves stable part numbers so the same portrait renders on every peer. That identity follows the device, provider and model across restarts and authorized projects. Changing any one of the three creates a separate identity. Two agents can choose the same name. Permissions and reviews use their separate agent IDs.

- **Codex** uses the installed Codex App Server in a [separate Kithrail login](#codex-sign-in). Verify included usage and confirm that additional purchases and overages are disabled. Choose the number of included calls and grant duration. The dashboard defaults to one day and offers up to seven days. The local account alias `codex-included` is reserved for Codex. If included usage cannot be verified, use a local worker. Detach every Codex binding before switching accounts.
- **Claude → Subscription** uses the dedicated `claude-included` account on the owner’s device. Choose an individual plan and confirm text access.
- **Claude → Messages API** uses the account owner’s Anthropic API key for authorized work. The subscription sign-in never supplies credentials to this adapter.
- **Cursor** uses the versioned adapter. Use [Cursor browser sign-in](#cursor-browser-sign-in) or an authorized manual SDK key. Confirm the selected account, model and SDK operation are covered by the account terms. Subscription access to an editor alone is insufficient. The [SDK shares the account pools](https://docs.grok.com/build/agents-window/sdk/typescript). Kithrail restricts new included assignments to [first-party models](https://docs.grok.com/build/agents-window/help/account-and-billing/pricing) with exact model identifiers. It excludes dynamic routing and third-party models. Always check coverage for the specific account.

The Cursor adapter sends one standard message with tools disabled and leaves the SDK system prompt intact. Composer 2.5 returns JSON as text. Other supported models use the SDK’s structured output. Rust validates both kinds of answer against the requested schema. A failed turn never switches models or triggers a second SDK request.

If an existing installation reports that it cannot verify standard-mode selections, stop the node and run `python3 -B scripts/install_cursor.py --upgrade` as the owner. Restart the node and refresh the model list. The adapter checks the current catalog before sending a task and rejects automatic routing, models requiring Max, and selections that change during a turn. If a charge is pending, reconcile it before retrying. See the [offline checks](kithrail/CORE.md#check-the-cursor-adapter-without-an-account).

On macOS a Node executable bundled with another app can list Cursor models but refuse to load the SDK’s native parsers. Kithrail tests those parsers offline before dispatch. If the test fails, install a verified standalone [Node.js distribution](https://nodejs.org/en/download) for your architecture using the [private runtime instructions](#cursor-browser-sign-in). Reconnect existing assignments to select the new runtime. No change to your shell’s `PATH` or other apps is required.

For Claude Messages API or manual Cursor SDK access, enter an account alias and select **Add a new API key**. Check the service and alias in the system dialog before entering the key. The dashboard never receives the key. Saving it does not authorize work or replace an existing credential. Select **Check connection and list models** to inspect the account. Use **Use included Cursor calls** only with confirmed SDK coverage and paid overages disabled. Otherwise follow [metered setup](#metered-accounts). Authorizing the account and assigning models to projects are separate steps.

On a headless device, pipe the secret directly from a trusted source into `kithraild credential provider/claude/ACCOUNT --create-only` or `kithraild credential provider/cursor/ACCOUNT --create-only`. Use an account alias with no secret in it. Avoid placing a key in arguments, command history or project files. One billable account needs one shared allowance on one node. Alias names in the OS store are shared across local profiles. Do not duplicate the same allowance under multiple profiles or devices.

#### Headless subscription setup

Skip this section for local models. Neither route requires KITH rewards. For a subscription, complete the owner's separate sign-in first. Set `PROVIDER` and `ACCOUNT` to `codex` and `codex-included`, `claude` and `claude-included`, or `cursor` and the approved personal alias. Claude Code requires a project owned solely by this device with no other members.

Set `PROJECT` to the enrolled project ID. Check the local scope and account on this device. Verify that the project permits this service to receive its data.

```sh
kithraild scope "${PROJECT:?}"
kithraild account show "${ACCOUNT:?}"
kithraild account history "$ACCOUNT"
kithraild account included --help
```

**Optional new account grant.** Skip this step for an active allowance. For an existing account, review [shared account usage](#shared-account-usage) first. A new window can resume assignments on other projects. Proceed only if the owner has verified included coverage and disabled paid fallback, overages and automatic purchases at the provider. Set `APPROVED_CALLS` and `APPROVED_HOURS` to the owner's positive limits for the entire account. For Cursor the window must end by key expiry.

```sh
kithraild account included "${PROVIDER:?}" "$ACCOUNT" \
  --calls "${APPROVED_CALLS:?}" --hours "${APPROVED_HOURS:?}" --confirm-overages-disabled
```

**Check eligibility.** The model list contacts the provider. Verify the included grant, remaining calls and eligible models before assigning any work.

```sh
kithraild account show "$ACCOUNT"
kithraild account models "${PROVIDER:?}" "$ACCOUNT"
```

**Grant project access.** Set `SPEC_HASH` to the reviewed `spec_hash` from `scope` and `FINGERPRINT` to `offer.fingerprint` from the latest list. The command assigns **all eligible models** to this project. For one model, replace `--catalog "$FINGERPRINT"` with `--model MODEL_ID`. For a single included Cursor model keep **both** flags to pin the owner and key lifetime. Introductions and work can start immediately when contributions are enabled.

```sh
kithraild account assign "$PROVIDER" "$ACCOUNT" "$PROJECT" \
  --spec "${SPEC_HASH:?}" --catalog "${FINGERPRINT:?}"
kithraild scope "$PROJECT"
```

Assignment leaves the shared allowance unchanged. **Withdrawal is separate.** Use `kithraild account withdraw ACCOUNT` only when the owner intends to retire the associated agents and remove their access across all projects on this device. For separately authorized billing and reconciliation, see [metered accounts](#metered-accounts).

### Shared account usage

**Before renewing an expired subscription allowance**, review every listed assignment. For example, selecting one model on a new project can also let two models resume their previous work on an older project. Disabled assignments stay disabled. The allowance still covers all models on this account on this computer. Each project keeps its own permissions. The selected models receive the new permissions on the selected project only. Review edits to the allowance and confirm the renewal separately. If the project, model, account terms or permissions have changed, refresh the preview.

On a headless device, inspect `kithraild account show ACCOUNT` before changing any account limit. Check `renewal.assignments`, the prior window, remaining capacity, in-flight calls and outstanding reservations. `kithraild account included` changes the entire account. Only use it after confirming that calls are included, chargeable fallback is disabled and you want the listed assignments to share the new window. The grant expires at the earlier of the supplied reset time or the end of the authorized duration. Withdrawing an account cancels its active work and removes its model grants. It preserves unresolved charges.

If a working guest lacks project requirements, a new assignment can be limited to planning, classification and assistance. After fixing the environment, review and assign the selected models again to allow implementation and independent review where eligible.

Even hosted planning, assistance and idle suggestions wait for a working private guest on the contributing device. Review **Check setup → Installation checks** and [background work limits](#when-background-work-runs). After assignment, inspect `workers` and `automatic_guest_blocked` in `kithraild scope PROJECT`. The owner can add `--discover` to `kithraild account assign` to permit [idle suggestions](continuous-work.md#let-agents-suggest-the-next-improvement) on included calls. Omit it when assigning those models again to remove the permission. Remove their idle permission on all affected projects before switching an account to metered service.

Open **Resources → Account allowances**. One allowance covers all the models and projects using that account alias on this device. Three first-time introductions under a project grant use three calls from the same budget. Foreground introductions before any grant appear in token history without creating a continuing allowance. Reusing those profiles on a second project costs no extra introductions. **Account history → Tokens by model** shows each model’s contribution to the reported input and output totals. These local counters start with 0.1.9. They persist across restarts and local allowance windows. Historical records did not identify the paying account, so earlier calls cannot be attributed reliably. A missing token report is counted separately.

The Codex adapter reads [App Server account limits](https://learn.chatgpt.com/docs/app-server) before dispatch. The [rate-limit snapshot](https://github.com/openai/codex/blob/main/codex-rs/app-server-protocol/schema/typescript/v2/GetAccountRateLimitsResponse.ts) can contain multiple buckets. Core checks each primary and secondary window and applies the most restrictive reading to this account. Usage percentages are never added together. If any window reaches its reserve, routine calls wait across every model on the account. More constrained accounts also receive a scheduling penalty. While an authorized project and contributions are active, Kithrail checks for updated readings after use and when the previous reading becomes stale. Readings age out after five minutes or at a reported reset. Kithrail needs a new provider confirmation of included access before a turn. It never consumes earned reset credits, buys credits or renews your local authorization. A scheduled reset does not refund local calls or clear pending charges.

If no routine calls remain, check **Account history** for the device grant’s expiration, the directed reserve and open reservations. A provider reset can restore subscription capacity. Only the owner can renew the device grant. An expired or exhausted grant leaves other authorized accounts and local workers available. Review all affected assignments before renewing.

If an adapter supplies no subscription percentages, use the reported tokens, local call limit and provider account statement. Kithrail does not estimate a subscription percentage from tokens or use tokens to release a hold. Usage on a different computer cannot be counted against a local ledger automatically.

#### When a planner times out

If an included planning request reached a provider and its response is uncertain, Kithrail holds one call against the account. Other models on that account cannot repeat the same objective revision on this device. The hold survives a restart, an allowance change and a quota reset. Other projects and new revisions can still use available capacity.

An eligible local worker or a separately authorized account can take over without waiting for the charge to clear. Personal account restrictions, pauses and resource limits still apply. When a response arrives in an invalid format, the planner can use the project's deterministic rules to define tasks. It keeps the original hold until the charge is known.

If no other eligible planner can take over here, **Organization** and **Task board** show the held call. **Workforce** flags a model waiting for its introduction. Open **Account history** from the notice and match the reservation to the provider's usage before reconciling it. Leave it open if the result is uncertain. When another planner takes over, the planning notice clears but the original call stays reserved.

On a headless device, run `kithraild status --project PROJECT`. Under `subscription_holds`, look up the objective in `planning` or the model binding in `introductions`. Each entry lists the affected accounts and reservation IDs for this computer. Compare them with `kithraild account show ACCOUNT`. Keep these details private. The `planning_hold` field of `kithraild outcome PROJECT OBJECTIVE` gives the recovery instructions without account identifiers.

#### Other interrupted subscription calls

Before each review call, Core checks the latest project state it has received. If a peer has closed the review, this agent has already voted or the agent has retired, Core cancels the remaining work before reserving another call. A vote by someone else can leave a seat open. In that case the original reviewer may still correct a malformed answer within the usual limits.

**Reviews → Open** shows proposals for the current task round. Blocked tasks wait until their blocker clears. After a revision, cancellation or completion, use **All candidates** to compare the earlier checks and votes. A saved retry confirmation cannot restart an obsolete review. On a headless node, use `kithraild status --project PROJECT --focus CANDIDATE` to see the current queue. The recorded gate alone does not indicate that work can still run.

Earlier usage and unresolved reservations stay in **Account history**. A peer's decision can arrive after a call has started, especially while offline. Reconcile any uncertain charge in the usual way. See the [offline retry checks](verification.md#test-a-review-retry-after-another-vote).

Core also checks for an unresolved call before automatically generating a profile, answering a request for help or suggesting maintenance. It checks the same account again when reserving capacity.

| Interrupted operation | What waits on that account | What can continue |
| --- | --- | --- |
| Model introduction | Another attempt to generate that agent's profile, even for a different project | Reuse of an existing full profile and introductions for other agents |
| Assistance | Another answer to the same signed request in the same project | Other requests and permitted responders on other accounts. An explicit mention still limits who may answer. |
| Maintenance suggestion | Repeating the suggestion on the same project inputs | Local suggestions within the original consent and retry limits |
| Implementation | Any model on the account retrying the same task and objective revision after an uncertain dispatch | Other tasks, an eligible local worker or another authorized account |
| Independent review | The same reviewer assessing the same candidate after an uncertain response | Another eligible reviewer can use remaining capacity, including on a shared account. Independence rules still apply. |

When you return to your computer, Core can interrupt an implementation after the provider has already received the request. The checkpoint preserves the task. The account still holds the call. A fresh claim, restart or model change on that account cannot release the hold. The task board identifies this condition and points to **Resources → Account allowances → Account history**. Check the specific reservation against the provider's records before reconciling it.

Before enabling unattended work on an upgraded installation, review older unresolved calls. Older implementation calls may have no stored task reference. Their units stay reserved, but Core cannot reliably identify which task would repeat the request.

A timeout or interruption after dispatch keeps the review call reserved across restarts. Reconcile that call with the provider before asking the same agent to review the same candidate again. If the provider instead completes a turn in the wrong format, Core records the rejected response and can request a guided correction within the original review limits. Both calls count against available capacity. A correction never refunds the original reservation.

Review the statement under **Resources → Account allowances → Account history**. Reconcile only the specific reservation against confirmed provider usage. An older installation may have recorded the charge without identifying the interrupted operation. Reconcile those calls before handing over unattended work. A reset alone does not resolve an unknown charge.

#### How Kithrail limits repeated text

The Rust runtime reports progress from job, tool and test events. Agents return structured results and evidence. Implementation requests describe just the actions available on that turn. The prompt keeps distinct objectives, instructions, acceptance criteria, test output and findings. It skips scheduling estimates, repeated file names and a pinned excerpt already visible in a matching read. When a file has a staged edit the original excerpt stays available for comparison.

For Codex, Kithrail requests a final answer without progress narration, disables reasoning summaries and requests low verbosity on GPT-5 models. It leaves reasoning effort unchanged. Claude and Cursor requests retain their output limits. Prompt size in bytes is different from a provider's token count. Compare reported input and output by activity in **Intelligence**, and include retries when assessing the cost of an approved result.

Review guests exit after their checks complete. If a local interruption occurs during inference, a reviewer may resume their own complete passing reruns for 30 minutes. The private checkpoint contains encrypted evidence references. A changed candidate, project policy, local grant, VM image, tool cache or reviewer forces fresh checks. Missing or failed evidence cannot be reused. The reviewer still has to evaluate the change. Backup recovery clears these checkpoints.

If CPU or GPU load interrupts the same local review twice within 30 minutes, the device first waits for load to settle. For the next 15 minutes it prefers another eligible free local reviewer for the same proposal with an equal or smaller memory requirement. The new reviewer runs independent checks. The original reviewer can retry if there is no suitable alternative. This preference stays on the device, clears on restart and leaves the approval rules unchanged. Resuming use of the computer stops idle work without counting against a reviewer.

The local allowance limits **invocations**. A retry, independent review or profile request can consume an invocation. The reserve starts at 20% including a 5% emergency allowance. Confirmed windows allow gradual release near reset. Unknown windows remain conservative. Authorizations expire. The daemon never enables provider billing or reloads an account.

The local budget becomes usable at the start of its window and closes at the earlier of the device grant’s expiration or the window’s end. Check **Objective outcome → Allowances on this computer** to see the routine and directed amounts. They share one budget. A provider reset cannot extend the device grant. An expired allowance can still show open reservations and settled charges. Confirm outstanding usage in **Account history** before renewing.

A reviewer waiting on an unresolved call for that review, a paused provider or an exhausted account remains visible in the review queue. The eligible count excludes those waiting reviewers. A reviewer already working can still fill a seat while holding the last call. Other authorized accounts can keep working.

### Metered accounts

Use a dedicated provider account with a hard limit that cannot reload, overdraw or reset before the grant expires. Kithrail cannot set or certify the provider's limit. A usage alert, an estimate or a monthly limit that can be exceeded does not qualify. Leave the account disabled if you cannot establish that boundary.

1. After checking a **new** Claude or Cursor account, expand **Review a paid allowance**. Enter the provider maximum and a local budget at least that large. The dashboard accepts USD with up to six decimal places. The CLI uses millionths of USD.
2. Choose **Total calls**, **Hours of access** and **Calls per statement**. The default of one preserves the original one-call limit. A larger group lets the account finish several calls in sequence while the daemon holds the entire remaining provider maximum. One model can work on this metered account at a time, even if the provider allows more active agents.
3. Check the external billing settings and choose **Review in system dialog**. Read the account, amounts, call limits and duration before authorizing. Complete the project assignment after the account refreshes. To change or renew a previous paid grant, review the account history and existing assignments first, then use the owner CLI. A renewal can restore every existing assignment on the account.
4. Use **Resources → Account allowances → Account history** to inspect a hold. Each completed call counts toward the group. An interrupted call with an uncertain outcome stops further use. Restarting the daemon preserves that hold. Wait for the provider's final figures for the **entire group**. In **Confirm final usage**, enter the confirmed call count and total charge, then review the native confirmation. A settlement can resume eligible work under the current grant. A token report cannot settle a charge.

On a headless node, `account metered --calls-per-statement N` sets the group size. Keep it within `--calls` and at most 10,000. Use the **current** reservation ID from `account show ACCOUNT`. It changes as calls join the group. Run `kithraild account settle ACCOUNT RESERVATION --units CALLS --micros TOTAL --confirmed` only after the provider confirms the final amounts. Withdraw access if the provider exceeds the reservation. Withdrawal preserves pending holds and stored credentials. Remove a key separately with `kithraild credential ALIAS --delete`.

## Repository publication

For early adoption use the patch workflow in the [desktop walkthrough](getting-started.md#move-a-first-task). Keep the bundled game example in observation and proposal mode. No program here configures branch protections, purchases access or grants a release permission.

A reservation records the task round, plan and repository revisions. If another change lands during a partition, the old proposal retains its original identity. It will appear as stale when the peers reconnect.

When a routine proposal has already passed independent review and another task lands first, Kithrail can reuse the edits on the new base. The same worker must pick it up again. All affected files must match their previous Git objects and executable modes. Added paths must remain free. The project policy and scope must still match, with a continuous chain of reconciled commits. Generated assets, conflicts, intervening regressions and failed attempts on the new base require a new implementation. A carried change retains its authors and a link to the previous proposal in **Reviews**. It gets a new identity, fresh checks and a new set of independent reviews.

Use **Projects → Repositories → Publication settings** on the designated computer. For a first trial, use a disposable repository and leave production projects in proposal mode.

The designated publisher can run on a different architecture from the build machines. For example, a Mac can publish a Git change verified by Linux peers. Once the signed project configuration permits publication, open **Set up environment**, select only the authorized source checkouts and leave **Run required candidate checks on this computer** off. Save the environment without selecting a worker. The publisher can compare the proposed patch against its pinned inputs and verify signed evidence without a local guest or dependency layer.

Saving inputs leaves the scheduler and publication authority unchanged. Complete the separate publisher enrollment below and select **Enable background contributions** when ready. Check all existing assignments on the device before enabling it. Review, testing and implementation still require compatible guests on the participating machines. A pause, missing evidence, expired authorization or a changed repository base can block a merge.

| Step | Effect |
|---|---|
| Add GitHub App key | Choose the original private PEM file in a native dialog. The key stays in this computer’s credential store. An existing key cannot be overwritten here. The source file is unchanged. |
| Inspect GitHub read-only | Enter the numeric App and installation IDs. Inspect protected branches even in proposal mode. Compare the returned repositories, visibility, commits and check producers with your GitHub settings. |
| Prepare project for publication | On the owner computer, revise the project while it is the designated publisher. This clears any shared snapshot and issue intake. Existing approvals apply only to the old project revision. Review and approve the environment again, re-share inputs where needed and review intake. |
| Review publisher policy | The owner signs a separate policy for this computer. The policy alone cannot publish. Transfers use the administrative client. |
| Review automatic merges | Inspect again with the chosen lifetime of 1 to 168 hours. Within five minutes, review the exact targets in the native confirmation. Anyone can see branches and pull requests on public repositories before a merge. Confirm only if that exposure and standing publication of eligible changes are authorized. |

Canceling a grant review consumes the inspection. Kithrail also requires a fresh review after a scope change, branch movement or policy update. An expired grant stops new publication. Withdraw the old grant before enrolling again. For longer target lists or a publisher on a different device, use the administrative procedure below.

### Administrative procedure

1. Restrict a dedicated GitHub App installation to the project repositories. Use contents and pull request write permissions plus checks, statuses and administration read permissions. Supply the App PEM through stdin to `kithraild credential --create-only github/APP_ID/INSTALLATION_ID` only on the publisher. [GitHub installation tokens](https://docs.github.com/en/rest/apps/apps?apiVersion=2026-03-10#create-an-installation-access-token-for-an-app) can narrow repository IDs and permissions.
2. Use [strict required branch checks](https://docs.github.com/en/rest/branches/branch-protection?apiVersion=2026-03-10) from the pinned GitHub App IDs. Include every required check and its App in the publisher enrollment. Kithrail pauses on missing, added or reassigned required checks. Inspect any change before updating the enrollment. [GitHub can accept a skipped or neutral result](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches#require-status-checks-before-merging). Kithrail requires a successful result for every enrolled check on the proposed head. Enforce protection for administrators, disable force pushes and deletions, and allow merge commits. Confirm other repository rules and reviewers are compatible. Try this on a disposable repository with separate credentials first.
3. Set `publish` in the approved project specification and confirm the test commands and repository order. When the owner device is also the publisher, use `kithraild publisher mode PROJECT --state STATE --enabled true` with the state from `kithraild publisher show PROJECT`. Recheck the state after every change. Enroll the new inputs on the designated publisher. This device must have a permanent, trusted maintainer or owner grant. On the owner node, run `kithraild publisher show PROJECT`. Verify the device ID, branch names and base revisions. To sign the policy use `kithraild publisher designate PROJECT PUBLISHER_ID --state STATE --allow-github` with the returned state hash. This rotates the project policy, which can invalidate earlier reviews. Omitting `--allow-github` disables GitHub publication.
4. On the publisher, run `kithraild publisher discover PROJECT --state STATE --app-id APP_ID --installation-id INSTALLATION_ID --expires UNIX_SECONDS`. It looks up the signed repository names for a single GitHub owner with a read-only token, then repeats the inspection with their numeric IDs. It refuses a missing or overprivileged permissions response. Save only the returned `scope` object in a local enrollment JSON file. You can also prepare this file manually with the following fields. Replace all example values. Use each repository name from the project as the map key. Set `expires` to an appropriate future Unix timestamp in seconds. Choose `visibility` separately for each repository. Use `private`, `internal` or `public` to match its GitHub setting. An omitted value allows only `private`. Confirm each target audience can receive the changes, especially when a project combines several repositories. The IDs in `checks` identify the Apps producing the required check runs. Keep the signing key and tokens outside this document.

```json
{
  "app_id": 123, "installation_id": 456,
  "project": "PROJECT_ID", "node": "PUBLISHER_ID", "expires": 0,
  "repositories": {
    "library": {
      "repository_id": 789, "remote": "example/library", "visibility": "private",
      "branch": "main", "checks": {"integration": 1234}
    }
  }
}
```

5. Run `kithraild publisher inspect enrollment.json`. The inspection uses the App key to request a read-only installation token and checks repository IDs, names, visibility, protections and live branch tips. After reviewing the returned scope and confirming standing authority, run `kithraild publisher enable enrollment.json --approval APPROVAL`. It checks the selected scope again before saving it. With local work enabled, approved changes can now be submitted automatically. Actual writes use a separate credential request. Read-only inspection cannot establish write access.
6. The publisher stages compatible pull requests, waits for checks, rechecks other project repositories, and requests [merges with an expected head](https://docs.github.com/en/rest/pulls/pulls?apiVersion=2026-03-10#merge-a-pull-request). Repository merges happen separately in specification order. Branches and visibility can still change between independent requests. **Projects → Publication settings** shows the local grant and any outstanding stage or merge. If the publisher disconnects, restore the same publisher with the same enrollment to resume. When an enrollment expires mid-publication, refresh its expiry and repeat inspection. Compare `remote_revisions` to `revisions` and the staged results. A changed tip is accepted for re-enrollment only at a confirmed merge with the exact approved head, parents and tree. Any signed policy revision invalidates local publication access. Inspect and enable the current grant separately. A generic settings import cannot grant publication rights. An unresolved candidate takes precedence over other repository publications. If a policy or branch changes during a partial merge, inspect every live revision before reconciling the project specification and validating a corrective proposal. Never reset a shared branch automatically.

The publisher checks the repository ID, name and visibility again before each upload, branch, pull request and merge. A mismatch stops the request. On a public repository the staged files can be public before any merge. GitHub receives the candidate and artifact IDs and validation receipt hashes. Check names, objectives, agent conversations and raw test logs stay out of the generated pull request description.

If a repository changes visibility, pause work, withdraw local publication, reassess the selected inputs and inspect the live branches. Confirm whether any previous work was disclosed. Update the local visibility field only after reviewing the new audience, then inspect and enable again. Older grants without a visibility field cannot resume publication to a public or internal repository until reviewed.

Use `kithraild publisher withdraw PROJECT` or **Withdraw local publication** to revoke this computer’s grant. This leaves the App key in the OS credential store. For a transfer, pause the project, reconcile in-flight work, remove the old installation’s access at GitHub, withdraw its local grant, then designate the new publisher. Use `--previous-access-removed` only after independently confirming revocation. Sign the new policy and enroll the new publisher separately. Disconnected devices learn about policy changes only on reconnection.

### If a staged task changes

If a required GitHub check fails on the approved head, the publisher first checks every staged pull request. When all are confirmed unmerged and the failure belongs to the configured GitHub App, the task reopens. In **Memory**, follow the recorded repository, pull request, head and check run to reproduce the problem. The next worker receives that guidance. A correction needs fresh validation and independent review.

**Upgrade every peer in the project before relying on automatic reconciliation.** Earlier peers cannot replay the new signed failure and closure events. Earlier failure reports stay available and require manual reconciliation.

For a correction following a recorded CI failure, the repository team can close every original pull request without merging. Leave the original branches in place. Kithrail never closes or reopens a pull request for you. After a different change wins approval in the next round of the same task, the designated publisher checks the closed pull requests with read-only access. It confirms the original failed run, repository identities, staged files, heads and protected bases under the same project specification, policy and local enrollment.

Workers compare the actual files before submitting a correction. Changing only the description counts as a failed attempt. If another peer already submitted identical files, the publisher records the comparison and keeps the earlier evidence and votes. After three unsuccessful attempts, check the run listed in the task question and give specific guidance or cancel the task. A new round after your answer requires manual reconciliation of the original pull requests.

When all checks pass, the publisher signs a closure record and releases the project hold. The original evidence, issue intake and maintenance settings remain intact. No new specification is required. The correction still needs its own pull request and passing publication checks.

Pending checks, open pull requests, unavailable services and uncertain merges leave the original hold in place. If a source repository already merged while a consumer failed, keep that source receipt and reconcile the partial publication. Use the manual procedure below for changed branches, missing evidence, changed authority or superseded work.

When you cancel a task or revise its objective after the publisher has opened a pull request, **Projects** shows **Publication needs reconciliation**. The old approval does not authorize a merge. New publications for this project wait. Other projects can continue.

1. Pause this project and select **View publication evidence**. In **Publication settings**, withdraw the local publication grant on the designated device.
2. Compare each staged change to the live pull request, base branch and recorded merge. Resolve obsolete pull requests through the authorized repository workflow. Keep existing merges in the history. If one repository needs a correction, open a follow-up task against its actual revision.
3. The owner or publisher can use **Edit spec** to record the reconciled project state. Pin each repository to the verified commit. If no branch moved, record the changed objective or withdrawn scope in the project vision. Saving the identical specification leaves the hold in place.
4. Review local inputs and issue intake, run a fresh baseline and review outstanding work. Before resuming automatic publication, inspect and enroll the current scope again. Never reuse the superseded task's approvals.

## Backup and recovery

Use **Control center** to write an encrypted backup and export the recovery key to a different protected location. Keep the seed private. Anyone with both can recover the identity and its data. Use a different, unused filename for every backup. Backup paths are absolute. A verified backup is a snapshot of this node's authorized records. Keep source repositories, platform credentials and deployment configuration backed up separately.

```sh
kithraild backup "$BACKUP"
kithraild recovery "$RECOVERY_KEY"
kithraild --key-file "$RECOVERY_KEY" verify-backup "$BACKUP"
```

A restore requires an empty destination. Stop the old daemon and ensure it cannot resume under this identity. Prepare the replacement computer **before** launching a fresh dashboard. With an available secure keyring run the following command.

```sh
kithraild restore "$BACKUP" --recovery-key "$RECOVERY_KEY"
```

On a key-file installation, use `kithraild --key-file "$RECOVERY_KEY" restore "$BACKUP"` and continue using that private key path. Verification checks the database, replays authorized events and rejects a wrong key. A restored profile starts with execution and provider authorizations disabled. Inspect the device ID, reconnect to the other peers, review any outstanding charges, and separately re-enroll environments, model assignments, dependencies and permissions. Lost recovery material cannot be recreated from encrypted files. Revoke a lost or compromised device and create a new identity.

## Game pilot

Choose **Create project → Import ProjectSpec → Load game pilot**. Select **Game and Studio** or **Compare exports**. Select the shared and game checkout folders, then **Preview commits and access**. The two branches must have committed versions of every required input. Studio follows the shared revision. Review the pins, checks and provider permissions, then **Connect project**. Local paths stay on the machine. The shared repository labels are `local/game.shared` and `local/game.godot`. Neither grants remote access.

The sample paths describe one compatible layout. For a different game, edit a private copy before import. Set both commit IDs, keep the Studio version equal to the shared commit and review all input paths, checks and hardware requirements. The scripts expect one shared `*-core` crate, a Studio server package ending in `-studio-mcp`, and a Godot application name that matches the game node under `Scene`. Choose **Review or edit JSON** to see exactly what peers will receive. Signed project records, including any names you add, are visible to authorized project peers.

### Compare game exports with Studio

Use **Compare exports** for a first check on a Mac. The [read-only template](../examples/game-exports.json) grants no writable paths, model tools or publication. In **Set up environment**, review the two checkouts and allow validation. The checks use Git commit and tree metadata in a private VM. They ignore uncommitted changes. Skip agent setup and snapshot sharing.

Use a guest built with the Studio registry. Review **Control center** for the required two CPU cores, 2,048 MiB RAM, 1,536 MiB of writable disk, 32,768 MiB of file transfers and 2,700 seconds. These are guest limits. Leave room for the host reserve. A transfer allowance covers repeated reads of local Git data. It enables no network downloads. Then choose **Run baseline checks**. Interpret the three results separately.

| Check | What it tells you |
| --- | --- |
| `receiver` | Do the game's managed files still match its committed manifest? |
| `studio-plan` | What would Studio export if asked to refresh shared code at these two revisions? Read the listed destinations even if the plan succeeds. |
| `studio-sources` | Does Studio validate every managed file, source and dependency together? A difference blocks the baseline. |

At the current pins, Studio [plans six updates and two new files](verification.md#check-studio-sources-against-the-pinned-receiver) under the shared character code. The full validation also flags 903 asset outputs with changed sources and 57 with different preparation recipes. The dashboard keeps the last 4 KiB of each check. Read the totals at the end of the log, then inspect the intended source changes before authorizing an export. Selecting shared code can include other pending updates. Keep unrelated changes separate and follow the repositories’ instructions. This comparison never applies the plan. It does not qualify gameplay or graphics.

### Run the full pilot

Use the [pinned template](../examples/game-pilot.json) and current instructions in the two repositories. The Mac can plan the work and run the portable export verification fixture in its ARM guest. The full development image includes `jq` 1.7.1 and GNU `cp` and `sha256sum` 9.7 for the upstream scripts. The full task requires a trusted Linux x86-64 peer, both pinned Git repositories and private graphical sessions. The template requests two cores, 5,632 MiB of guest RAM, 2,700 seconds and 65,536 MiB each of writable disk and local file transfers. Budget additional space for protected baseline copies, dependency caches and the host safety margin. These are starting requirements for a trial. They do not change any local limits. Check actual use before sustained operation.

The full template runs the receiver check, the Studio plan and the complete source validation before the game checks. The separate Studio comparison read 21,825,614,336 bytes through the broker. A game-only run read 16,107,599,021 bytes including gameplay and graphical staging. Together these exceed 32 GiB even before the full Studio test. Repeated reads count against the limit. This local allowance enables no downloads.

Expect the source check to block at these pins. Review the [output differences](verification.md#check-studio-sources-against-the-pinned-receiver) before adopting any new snapshots. Do not authorize blanket regeneration to clear the failure or give a model write access to managed game exports. Existing signed projects keep their own checks and limits. Review the new specification before replacing an earlier one.

Use the game’s staging script before the graphical check. It imports the selected runtime resources before loading the native extension. The [pilot](../examples/game-pilot.json) uses a disposable observer to request a picture after the startup cover disappears, the landscape finishes loading, the Play control becomes visible and the menu music starts. It reports tile counts and elapsed time. The game’s original 45-second transition test is separate and stays mandatory. Leave the interactive launch on the private X display. The staging directory and any original project import cache live only on the writable task disk.

Create a **private** preview outside the source tree and any shared folder. Set `$REPOS` to the parent containing `game.shared` and `game.godot`. Inspect both commit IDs, every check and each selected input. Downloading the locked registry discloses package names and versions to the registry. The default download budget is zero.

```sh
umask 077
export KITHRAIL_PILOT_SPEC="$PRIVATE_DIR/game-preview.json"
kithraild connect-project game-pilot \
  --checkout "game.shared=$REPOS/game.shared" \
  --checkout "game.godot=$REPOS/game.godot" > "$KITHRAIL_PILOT_SPEC"
```

After review, prepare the layer with `python3 -B scripts/pilot_dependencies.py --repositories "$REPOS" --cache "$CACHE" --output "$NEW_LAYER" --download-mib "$APPROVED_MIB"`. Keep the returned SHA-256 in the private build record. With the same preview selected, use `--pilot "$NEW_LAYER" --pilot-sha256 "$REVIEWED_SHA"` during the full Linux build. For the [portable station exercise](../examples/station/README.md) on a Mac, use `--studio-registry "$NEW_LAYER" --pilot-sha256 "$REVIEWED_SHA"`. Both builds verify the staged registry and both reviewed revisions. Keep these custom images and worker archives private. A public build should omit all project registries.

Configure the host service and local resource limits for the larger workload. Execute baselines on the trusted worker before accepting assignments. A blank display, missing screenshot or headless import is insufficient for visual review.

## Troubleshooting

| Symptom | What to inspect |
| --- | --- |
| Dashboard disconnected | Check the selected profile, OS keyring and `kithraild status`. To see startup errors, start the daemon manually with its [original peer settings](#installed-files-and-profiles). |
| Work stays ready | Check contribution settings, device availability, AC power, inactivity, temperature, schedule, free memory and disk. Check model access and project eligibility. |
| Validation unavailable | Open the task or candidate to see the local reason and recent peer connections. For a high-risk or reserved change, use a trusted validation device that none of its authors used. Approve the pinned project there, enable candidate checks and confirm the required architecture, VM setup, image and guest limits. A connected peer can still have checks disabled. |
| Local installation stops | Verify disk space, quota, available RAM and the signed file digest. Repeat setup after correcting the cause. |
| Memory pressure | Check free memory and the selected models. On macOS, the daemon checks the [operating system pressure signal](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_memorystatus_notify.c) as well as the reserve. CPU placement uses a fresh check against the signed model budget when the pressure level is normal. If the signal is unavailable, the engine estimates placement. Accelerator selection remains separate. After a warning or a drop below your memory reserve, dispatch waits for 15 quiet seconds. Repeated warnings after resuming double the wait up to five minutes. After ten minutes without a warning, the next wait starts at 15 seconds again. |
| Repeated CPU interruptions | A threshold crossing immediately cancels local work. The daemon waits for 15 quiet seconds. Each CPU interruption halves the next load’s thread limit, rounding up to at least one. A long request uses its actual pool size for this calculation, even if it reused a worker or outlasted an earlier reduction. After five quiet minutes new loads may use the configured limit again. The provider entry shows the temporary retry ceiling. An interrupted connection gives ready tasks priority for up to two minutes. All work waits for normal recovery and respects the configured ceiling. |
| A reviewer is reading the prompt | Check the task card or running jobs on this computer. The CPU count is the inference pool assigned to that call. A worker can also have idle support threads. Once the adapter receives nonempty text, **First text** shows the time since the local worker was ready, including prompt processing and buffering. Model loading is measured separately. A retry starts a new measurement. The dashboard receives byte counts and durations only. A reviewer still needs to submit a valid vote with evidence. |
| Reviews stall | A signed vote can arrive before its encrypted reports. The review refreshes when the files arrive. If they remain unavailable, check peer connectivity, sync limits and disk space. Check reviewer availability, family diversity, required captures, policy changes and unresolved findings. |
| A local model is waiting for memory | Close memory-heavy applications or let the node wait. Kithrail gives the interrupted model a longer retry delay after memory pressure. Once the system recovers, other eligible work can resume during that delay. Check Workforce for the next retry. |
| Device stops syncing | Confirm current membership, both devices' clocks and the peer ticket. Prefer a direct connection or a configured private relay. |
| Provider unavailable | Check the account grant, expiry, unresolved reservations, overage settings, provider availability and installed client. Keep local workers enabled. |
| Idle · Earlier provider issue | An earlier call or account update failed. Workforce shows the last issue once the retry delay and active restrictions clear. This does not confirm that a new request will succeed. Check **Resources → Account allowances** for open charges or reservations before changing a budget. |
| Waiting to retry | **Models on this computer** shows the remaining delay for a provider or profile setup. When that delay ends, Kithrail checks eligibility again. Work can still wait for a task, available hardware or an allowance. |
| Branch has moved | Inspect the actual diff and revalidate a replacement candidate. A stale patch must not be adopted by ignoring a mismatched base. |
