# Native build checks

The [Native builds workflow](../.github/workflows/build.yml) builds the daemon and the Tauri desktop with its bundled dashboard on five standard GitHub-hosted runners. Each job checks the native Rust host triple before compiling. The matrix uses 64-bit targets throughout.

| Operating system | Runner | Rust host and target | Scope |
| --- | --- | --- | --- |
| Windows ARM64 | `windows-11-arm` | `aarch64-pc-windows-msvc` | Dashboard, daemon and peer coordination |
| Windows x86-64 | `windows-2025` | `x86_64-pc-windows-msvc` | Dashboard, daemon and peer coordination |
| macOS ARM64 | `macos-15` | `aarch64-apple-darwin` | Dashboard, daemon, guest launcher and CPU worker |
| Linux ARM64 | `ubuntu-24.04-arm` | `aarch64-unknown-linux-gnu` | Dashboard, daemon, guest launcher and CPU worker |
| Linux x86-64 | `ubuntu-24.04` | `x86_64-unknown-linux-gnu` | Dashboard, daemon, guest launcher and CPU worker |

## Read a run

Check the commit SHA and all five conclusions in [Actions](https://github.com/KithrailLabs/kithrail/actions/workflows/build.yml). Each runner installs the locked frontend dependencies without lifecycle scripts, checks and builds the Svelte UI, then links the Rust programs with the lockfile enforced. Linux and macOS run the full standard Cargo suite. Windows links every test binary for its host and runs selected tests, including the planning and review prompts. Unix process signals, file modes and guest tests stay on Unix hosts. Tests marked `ignored` require separate checks with their stated prerequisites.

Each runner builds the TypeScript Cursor adapter and tests cancellation, tool refusal and final receipts with synthetic responses. Four runners also load the SDK without signing in. The pinned SDK lacks a native Windows ARM64 package. A successful import on Windows x86-64 does not grant the Windows daemon permission to launch a provider.

The macOS and Linux jobs build the separate Rust inference worker using its own lockfile. They check the CPU backend, stream boundaries and tensor operations with synthetic inputs. An empty-cache regression checks that a newly fetched crate is verified against its pinned digest. These jobs never download model weights.

Native tests cover project rules, local IPC, scheduling, encrypted storage, avatar generation, device and project license limits, independent operator groups, model reports and provider limits. Disposable daemon profiles exercise backup and restore, device enrollment, loopback sync, private contribution receipts and revocation. Each platform checks that a queued notification cannot contact a revoked peer. It also checks recovery after gossip loss, an unresponsive first handshake and an owner leaving the old topic after key rotation. The Windows jobs exercise the named pipe, account-only file access and refusal to run unsupported local helpers.

Both Windows jobs also run the agent lifecycle and hardware replacement tests. They reopen a mixed roster of twelve synthetic profiles, check that each keeps its own usage and verify that enrollment alone grants no work. The headless test reads the daemon’s actual `doctor --verify` report before starting a peer. The reported OS and architecture must match the running binary. On Windows it must explicitly report coordination only, with the guest host, helper, sandbox and model worker all unavailable.

The two Linux jobs also verify peer trial accounting and assemble the installed documentation in a temporary directory. They check local links, headings, example files and license texts. Guides and examples open offline. Links to files that ship only in the repository use the build's Git revision when available.

Both jobs resolve the [two development workspaces](continuous-work.md#connect-the-checkout-once) from their selected manifests in separate temporary directories. Cargo checks local dependencies for every target, including the Windows helper. This catches missing paths that a full checkout would supply. The private guest tests run the actual suites separately.

The workflow runs on pull requests, pushes to `main` and `ci/native-builds`, and manual dispatch. It requires a public repository, reads repository contents with no write permission, persists no checkout credentials and uses no provider secrets. Jobs finish independently. A newer commit to the same ref supersedes an older run. A skipped matrix does not establish compatibility.

Each runner checks for three native resource samples within 20 seconds, each under the daemon’s 700 ms deadline. The headless test also checks the running daemon's processor count and memory before selecting a local team. Project inspection can show the platform immediately. A stalled session service must leave the idle state unknown. The [emulated Linux node test](../scripts/linux-node-check.sh) exercises a deliberately stalled service while changing the memory limit.

Temperature discovery and polling run on a separate thread so a slow hardware driver cannot hide CPU, memory or activity readings. A thermal probe taking 700 ms or longer is rejected. Readings expire 1.1 seconds after the probe started. While waiting for a fresh result, local inference and guest dispatch remain blocked. A completed inventory reporting no sensor is distinct from a missing response. Losing the only previously detected sensor also pauses work.

On Apple Silicon, Kithrail keeps checking known sensors while macOS lists available devices. Only one lookup can be pending per reader. The lookup cannot extend the previous inventory's 30-second lifetime. Before accepting replacement handles, Kithrail checks every previously readable sensor and obtains a new reading within the same 700 ms limit. During the switch it keeps the highest temperature seen on the active sensors, the initial scan and the fresh replacement readings. An empty list, an incomplete result or a failed lookup leaves dispatch waiting for a fresh measurement.

To exercise these cases without changing the computer's temperature or power settings, run `cargo test --locked -p kithrail-inference --lib monitor::thermal`. The tests simulate delayed discovery, a heating CPU, a lost sensor and a disconnected lookup worker.

The worker’s development profile optimizes the locked `gemm-f16` kernel separately. The generic Linux ARM64 build can then keep both the baseline path and the path selected on processors with half-precision arithmetic. Avoid adding a global CPU feature flag when reproducing the job.

On Apple Silicon use Rust 1.98 or later for the worker. The build-local Candle reader uses [signed dot products](../workers/inference/arm.rs) only on little-endian macOS targets with NEON and `dotprod` already enabled by the compiler. The package script checks the NEON source digest and counts each changed operation. The [four-row K path](../workers/inference/arm_k.rs) runs on a single worker thread with an output width of at least 128 and inner dimension from 256 through 12,288 in steps of 256. A separate eight-row path handles Q8_0. Targets without the required CPU features use the original instructions. Run the following twice on the same machine to exercise the mapped reader against both builds. Direct Cargo invocations omit the build-local modifications.

```sh
python3 -B scripts/model_build.py test --offline --release --test pages -- --test-threads=1
python3 -B scripts/model_build.py --stock test --offline --release --test pages -- --test-threads=1
```

The tests compare the exact output bits, the original lane assignments at every signed byte pair, row counts around multiples of eight, both thread settings, invalid lengths and partial input groups. On other targets the portable mapping tests still run where supported. Use an end-to-end model trial to measure application latency.

### Check Linux guest isolation

On pushes to this repository, the standard GitHub-hosted Linux x86-64 job checks for `/dev/kvm`. GitHub treats [nested virtualization as experimental](https://docs.github.com/en/actions/concepts/runners/github-hosted-runners). The other four jobs do not boot a guest. macOS and Linux ARM64 compile the launcher and run ordinary tests. Check a signed Apple guest separately.

Open the Linux x86-64 job summary and download the artifact named `kvm-<commit>-<run ID>-<attempt>` within 30 days. Its only file is `receipt.json`, at most 4 KiB. Match the repository, full commit, ref, run ID and attempt against the Actions run. Compare `sha256sum receipt.json` with the receipt digest in the summary. The [receipt writer](../scripts/hosted_kvm_receipt.py) checks the expected test groups in order. It records each group only after its tests pass and the host verifies a free slot and empty workspace. The cleanup times measure those checks in milliseconds. Guest output and machine paths stay out of the receipt.

| Receipt status | Meaning |
| --- | --- |
| `passed` | The Firecracker step succeeded and every expected group completed. Expect six groups on `main` and ten on `ci/native-builds`. |
| `skipped` | The runner lacked KVM. The guest step shows as skipped and the build can still be green. |
| `failed` | The guest step failed or the evidence was incomplete or inconsistent. A partial list records progress only. The workflow attempts to retain this receipt even on failure. |

Treat a missing or mismatched receipt as unverified. A cancellation, an earlier build failure or an upload failure can leave no artifact. This record documents a hosted test of one commit. Physical host qualification, installed package recovery and independent review remain separate.

The [hosted check](../scripts/check_hosted_kvm.sh) builds the musl guest, verifies the pinned Alpine images and checks both the release archive and individual binaries from [Firecracker 1.18.0](https://github.com/firecracker-microvm/firecracker/releases/tag/v1.18.0). It installs a single jail slot on the disposable runner. An unprivileged test process uses the regular socket service. The tests verify a private edit, host file and environment separation, loopback-only networking and a second boot with fresh storage. They use no project checkout inside the guest or provider credentials.

Two more guests [exercise interruption](../crates/isolation/tests/support/interruption.rs). One loses permission during a long check. The other loses its controller without a normal shutdown. Each time the runner checks that the service released its slot and removed the jail before starting another guest. A fresh guest repeats the private edit in the same slot. A leftover disk or a cancelled workspace that can still admit a new call fails the job.

On `main` the runner builds a pinned tool image with `scripts/devkit.py --no-compiler --display`. It supplies Git, Bash, Make, Python and a private software display. The native build branch adds Rust 1.99.1, standard Godot 4.7.2 and Blender 5.1.2 using `--blender`. Neither image needs a project registry. The larger image is capped at 3,584 MiB. The runner stages the required test programs and clears its Cargo build directory before assembling that image.

On `ci/native-builds`, [`actual_development_tools`](../crates/isolation/tests/appliance.rs) checks loopback, local Git operations, Python, Make, a compiled C archive and an offline Cargo test. A separate private guest compiles all six [Rust examples](../crates/runtime/src/benchmark/review.rs) and compares each output against an independent calculation. Three edits must pass and three must fail despite a successful exit and a misleading message. The guest runs fixed test inputs without model weights. [Model accuracy](verification.md#test-review-accuracy) is measured separately.

On `ci/native-builds`, look for `actual_graphics_diagnostic` and `actual_blender_diagnostic` in `completed_groups`. The first guest builds and displays Kithrail’s [sample shelter](../examples/station/README.md). A second guest also imports and re-exports it with Blender, checks its geometry and compares two Godot frames. The test reopens the returned PNG after the guest has shut down, verifies its digest, checks the workspace is empty and waits for the jail slot to become available.

The [appliance tests](../crates/isolation/tests/appliance.rs) compare the guest's files with a pinned commit, leave an uncommitted change on the host and check that unrelated Git objects remain inaccessible. Two workspaces read the same immutable source on demand. The display test verifies actual pixels in a 1024 × 640 X11 session. A planted image file, a near match for a capture cue and a cue printed on the wrong output stream cannot substitute for the requested scene.

Seven examples exercise known good and defective implementations. The [five-peer exercise](../crates/runtime/src/tests/search.rs) then introduces a faster search that returns equal matches in the wrong order. The peers check the proposed code in private guests, reproduce the defect, resolve a credit dispute and review a correction. The provider responses are scripted. The guest runs, encrypted records and recovery are real.

Pull requests, self-hosted runners and other repositories skip this step. Use the [Linux installation procedure](operations.md#linux-host-setup) to qualify the actual worker separately.

### When a guest tool cannot be downloaded

The [tool downloader](../scripts/devkit.py) fetches several locked packages concurrently. The last filename printed can belong to a different request. Use the original host, filename and status in `Could not fetch` to identify the failed request. Redirect parameters and response bodies stay out of the log.

Connection interruptions, HTTP 408, 429 and selected server errors allow at most three attempts in total. Each attempt starts with an empty temporary file. Long or date-based retry instructions end this run. Access refusals, certificate failures, oversize files and incorrect hashes stop the download. The cache accepts a file only after its size and SHA-256 pass. If preparation fails, the runner has no new guest result. Keep the pin and the VM checks in place while investigating.

## What a passing job means

On a trusted push, each hosted Linux runner starts an offline daemon under a disposable profile. It opens the real Tauri dashboard twice on separate virtual displays, checks that the same idle device answers before and after each connection, then shuts down the daemon and checks that its socket is gone. This runs before Firecracker image preparation can remove the build outputs.

These development jobs use no provider accounts, run no model generation and do not sign or distribute packages. Check the separate Firecracker receipt for KVM availability and guest results. Use the [release checks](verification.md#stable-release-gates) before distributing builds.

Windows keeps the default profile under `%LOCALAPPDATA%\Kithrail` and uses the user's credential store. Only the local user can open the control pipe. Windows has no isolated development backend in this build. Enroll a compatible execution peer for work that requires a private guest. Hosting a dashboard on ARM64 also does not turn a project requiring x86-64 into an ARM64 workload.

Use the [installation guide](operations.md#build-from-source) to provision Apple Silicon or Linux x86-64 workers. A Linux ARM64 launcher build still needs a suitable host service, guest image, toolchains and live isolation tests before worker qualification.

## Reproduce the build

Use a disposable source directory with an external Cargo target directory. Select the row's native stable toolchain, Node 24, Python 3.11 or later and the platform dependencies from the workflow. On Windows use the MSVC build tools for the selected architecture and a compatible WebView2 runtime. The Windows daemon reserves 8 MiB of main-thread stack for debug startup. This also applies to a normal build outside Actions.

```sh
rustc -vV
cd desktop
npm ci --ignore-scripts --no-audit --no-fund
npm run check
npm run build
cd ../workers/cursor
npm ci --ignore-scripts --no-audit --no-fund
npm run build
node --test tests/turn.mjs
cd ../..
cargo build --locked -p kithraild -p kithrail-desktop
cargo test --locked --workspace --no-run
cargo test --locked --workspace --test organization -- --test-threads=2
cargo test --locked --workspace --test peers -- --test-threads=1 notifications_query_only_the_current_sending_member owner_leaving_the_old_topic_prompts_a_membership_check pause_delivery_and_custody_survive_disconnect_and_encrypted_recovery
cargo test --locked -p kithrail-sync --lib a_silent_first_handshake_refreshes_the_enrolled_contact
cargo test --locked --lib -p kithrail-core -p kithrail-protocol -p kithrail-scheduler -p kithrail-avatar -p kithrail-store -p kithrail-windows
cargo test --locked --no-fail-fast --workspace --test accounts --test contribution --test headless -- --test-threads=1
```

Except on Windows ARM64, use `node workers/cursor/dist/main.js --probe` to verify SDK loading. On macOS and Linux, also run the following commands from the source root.

```sh
cargo build --locked -p kithrail-isolation --bin kithrail-vm
cargo test --locked --workspace --no-fail-fast -- --test-threads=2
python3 -B scripts/model_build.py test -- --test-threads=2
(cd scripts && python3 -B -m unittest test_model_build)
```

Use the [workflow](../.github/workflows/build.yml) for the Windows runtime, provider and desktop test filters. On Linux, run `python3 -B -m unittest discover` from `scripts` to check the packaging and trial tools. CI supplies the full matching `--target` explicitly for each Rust command. Keep test data and generated output outside a working checkout.
