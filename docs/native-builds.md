# Native build checks

The [Native builds workflow](../.github/workflows/build.yml) builds the daemon and the Tauri desktop with its bundled dashboard on five standard GitHub-hosted runners. Each job checks the native Rust host triple before compiling. The matrix uses 64-bit targets throughout.

| Operating system | Runner | Rust host and target | Scope |
| --- | --- | --- | --- |
| Windows ARM64 | `windows-11-arm` | `aarch64-pc-windows-msvc` | Dashboard, daemon and peer coordination |
| Windows x86-64 | `windows-2025` | `x86_64-pc-windows-msvc` | Dashboard, daemon and peer coordination |
| macOS ARM64 | `macos-15` | `aarch64-apple-darwin` | Dashboard, daemon and guest launcher |
| Linux ARM64 | `ubuntu-24.04-arm` | `aarch64-unknown-linux-gnu` | Dashboard, daemon and guest launcher |
| Linux x86-64 | `ubuntu-24.04` | `x86_64-unknown-linux-gnu` | Dashboard, daemon and guest launcher |

## Read a run

Check the commit SHA and all five conclusions in [Actions](https://github.com/KithrailLabs/kithrail/actions/workflows/build.yml). Each runner installs the locked frontend dependencies without lifecycle scripts, checks and builds the Svelte UI, then links the Rust programs with the lockfile enforced. It links every test binary for that host and runs selected tests. Platform-specific tests use their native APIs. Unix process signals, file modes and guest tests stay on Unix hosts.

Native tests cover project rules, local IPC, scheduling, encrypted storage, avatar generation, device and project license limits, independent operator groups, model reports and provider limits. Disposable daemon profiles exercise backup and restore, device enrollment, loopback sync, private contribution receipts and revocation. Each platform checks that a queued notification cannot contact a revoked peer. It also checks that gossip loss leaves durable records recoverable. The Windows jobs exercise the named pipe, account-only file access and refusal to run unsupported local helpers.

The two Linux jobs also verify peer trial accounting and assemble the installed documentation in a temporary directory. They check local links, headings, example files and license texts. Guides and examples open offline. Links to files that ship only in the repository use the build's Git revision when available.

Both jobs resolve the [two development workspaces](continuous-work.md#connect-the-checkout-once) from their selected manifests in separate temporary directories. Cargo checks local dependencies for every target, including the Windows helper. This catches missing paths that a full checkout would supply. The private guest tests run the actual suites separately.

The workflow runs on pull requests, pushes to `main` and `ci/native-builds`, and manual dispatch. It requires a public repository, reads repository contents with no write permission, persists no checkout credentials and uses no provider secrets. Jobs finish independently. A newer commit to the same ref supersedes an older run. A skipped matrix does not establish compatibility.

## What a passing job means

These are development builds. The jobs do not sign or distribute packages, bundle weights, run the optional inference worker, start a desktop session or require hardware virtualization. The tests use no provider accounts. Use the [release checks](verification.md#stable-release-gates) before distributing builds.

Windows keeps the default profile under `%LOCALAPPDATA%\Kithrail` and uses the user's credential store. Only the local user can open the control pipe. Windows has no isolated development backend in this build. Enroll a compatible execution peer for work that requires a private guest. Hosting a dashboard on ARM64 also does not turn a project requiring x86-64 into an ARM64 workload.

Use the [installation guide](operations.md#build-from-source) to provision Apple Silicon or Linux x86-64 workers. A Linux ARM64 launcher build still needs a suitable host service, guest image, toolchains and live isolation tests before worker qualification.

## Reproduce the build

Use a disposable source directory with an external Cargo target directory. Select the row's native stable toolchain, Node 24 and the platform dependencies from the workflow. On Windows use the MSVC build tools for the selected architecture and a compatible WebView2 runtime. The Windows daemon reserves 8 MiB of main-thread stack for debug startup. This also applies to a normal build outside Actions.

```sh
rustc -vV
cd desktop
npm ci --ignore-scripts --no-audit --no-fund
npm run check
npm run build
cd ..
cargo build --locked -p kithraild -p kithrail-desktop
cargo test --locked --workspace --no-run
cargo test --locked --workspace --test organization -- --test-threads=2
cargo test --locked --workspace --test peers -- --test-threads=1 notifications_query_only_the_current_sending_member pause_delivery_and_custody_survive_disconnect_and_encrypted_recovery
cargo test --locked --lib -p kithrail-core -p kithrail-protocol -p kithrail-scheduler -p kithrail-avatar -p kithrail-store -p kithrail-windows
cargo test --locked --no-fail-fast --workspace --test accounts --test contribution --test headless -- --test-threads=1
```

On macOS and Linux also run `cargo build --locked -p kithrail-isolation --bin kithrail-vm`. Use the [workflow](../.github/workflows/build.yml) for the exact runtime, provider and desktop test filters. CI supplies the full matching `--target` explicitly for each Rust command. Keep test data and generated output outside a working checkout.
