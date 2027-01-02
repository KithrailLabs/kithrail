# Sources and third-party notices

Kithrail is a private source build. The package is assembled locally from locked dependencies. No model weights, provider keys, GitHub App installations, account sessions or private game source trees are stored in this repository. Check the exact build inventory and satisfy applicable notice, source and redistribution requirements before distributing a package.

## Models

The signed catalog specifies the upstream revision, SHA-256 digest, byte count and allowed roles for each file. The runtime verifies these before loading. The model cards identify all four as Apache-2.0. The [license text](../packaging/licenses/Apache-2.0.txt) is included.

| Upstream | Quantization | Delivery |
| --- | --- | --- |
| [Qwen3 0.6B](https://huggingface.co/Qwen/Qwen3-0.6B-GGUF) | Q8_0 | Bundled by default |
| [Qwen2.5 Coder 1.5B Instruct](https://huggingface.co/Qwen/Qwen2.5-Coder-1.5B-Instruct-GGUF) | Q4_K_M | Optional download or team bundle |
| [Qwen3 1.7B](https://huggingface.co/Qwen/Qwen3-1.7B-GGUF) | Q8_0 | Optional download or team bundle |
| [Qwen3 4B](https://huggingface.co/Qwen/Qwen3-4B-GGUF) | Q4_K_M | Optional download or team bundle |

User-imported Ollama weights stay on the importing device. The package does not redistribute those weights or the Ollama application. See [model licenses and provenance](models.md) for the local and shared controls. The text matcher compares normalized fingerprints from [SPDX license-list-data v3.25.0](https://github.com/spdx/license-list-data/tree/v3.25.0/text) and the listed notice variants in [the matcher](../crates/inference/src/ollama/license.rs). Keep a copy of the upstream model terms for your records.

The Rust inference worker uses [mistral.rs 0.8.1](https://github.com/EricLBuehler/mistral.rs/tree/9397956728e6508d1c7a288043161ad1d70b658f) under the [MIT license](../packaging/licenses/mistralrs-0.8.1.txt). The worker has its own Cargo manifest and lockfile. [The build script](../scripts/model_build.py) patches checksum-verified build copies of the Qwen loaders with [CPU token lookup](../workers/inference/lookup.rs). For macOS it adds a [read-only CPU storage implementation](../workers/inference/pages.rs) to [Candle 0.10.2](https://docs.rs/candle-core/0.10.2/candle_core/). This uses the locked [memmap2 mapping API](https://docs.rs/memmap2/0.9.12/memmap2/struct.MmapOptions.html). The optimized package includes the modification sources in its notices.

The macOS modification also includes the [Apple Silicon CPU path](../workers/inference/arm.rs) for selected quantized dot products and grouped Q8_0 prompt rows, plus [four-row K-format processing](../workers/inference/arm_k.rs). The [bundle verifier](../scripts/verify_bundle.py) compares the packaged Rust files with the approved checkout.

## Application

The transport uses [postcard 1.2.0](https://docs.rs/postcard/1.2.0/postcard/) under the upstream MIT or Apache-2.0 terms. The mirror in `crates/core/vendor/postcard-1.2.0` keeps all Rust sources, tests, benchmarks, notices and the upstream version intact. Its Cargo manifest disables publishing and removes the default `heapless-cas` feature to avoid the [legacy heapless implementation](https://rustsec.org/advisories/RUSTSEC-2026-0575.html) pulled in by iroh. Core uses standard-library serialization. [The comparison test](../scripts/test_postcard.py) checks the upstream source tree, package checksum and permitted manifest differences. Remove the mirror once the transport releases omit this default.

The Rust workspace and model worker use separate lockfiles. The local package places both in `licenses/`. The [Rust notice inventory](#rust-notice-inventory) covers both lockfiles, including optional dependencies and other targets. Direct dependencies include Tokio, Serde, tracing, SQLCipher via rusqlite, iroh, iroh-gossip, iroh-blobs, ed25519-dalek, hpke, chacha20poly1305, rmcp, sysinfo, resvg, objc2 and Tauri. The desktop uses Svelte, the Tauri JavaScript API and Lucide. The Inter and JetBrains Mono fonts come from Fontsource. See `desktop/package-lock.json` in the source and the font and library notices under `licenses/` in a desktop package.

The optional Cursor adapter source is included with a dependency lockfile. Installation obtains [the official SDK](https://www.npmjs.com/package/@cursor/sdk) separately. Codex, Claude and Cursor are third-party services. Their terms, accounts, official clients and branding remain separate from Kithrail.

### Rust notice inventory

[The collector](../scripts/rust_notices.py) checks each available archive against its locked SHA-256 before reading it in memory. It retains matching root license, copyright, copying, notice and Unlicense files, plus text in standard license directories. Exact duplicates share a single text with every package and filename listed above it. The output is `licenses/rust-dependencies.txt`. The two patched dependencies use separate upstream pins. If the postcard archive is absent, the local build preserves the mirror's two notices and still reports a missing archive.

The locked `r-efi` 5.3.0 and 7.2.0 archives put their terms in `AUTHORS`. Both files are included in full. The collector also retains the reviewed comment headers from `fxhash`, both `selectors` versions and both Windows GNU `winapi` target packages. A `HEADER-` label identifies a source excerpt. For example, `HEADER-src_lib.rs` refers to the opening comment of `src/lib.rs`. The exact byte counts and digests limit each excerpt to its notice. Header-only packages stay on the review list.

Some published crates declare terms and omit the corresponding files. For these crates, [the source index](../packaging/rust-upstream.json) records the declarations, matching upstream revisions and available document hashes. The package lists these in `licenses/rust-upstream.txt` and includes each available pinned text once. The file identifies any missing documents and the declarations requiring separate review.

When reviewing `libappindicator-sys` 0.10.0, compare the `LICENSE-APACHE` and `LICENSE-MIT` files under `libappindicator` 0.10.0 in the inventory. The published crates identify the same revision `d9cfa26a20f9f1f91869d0253acd7d5adeda9999`. The parent manifest points to `sys/`. The child remains on the separate review list.

For [a repeatable comparison](operations.md#check-rust-notices), prepare the inputs once and use the same cache when packaging and checking. Review changes to the dependency set against the actual crate archives and their recorded source revisions before updating the index. The inventory checks bytes. Review applicable terms, exceptions, attribution and source obligations separately for the artifacts and weights you intend to distribute.

## Development guests

- The base uses Alpine Linux 3.23.8 virtual and minirootfs releases for aarch64 or x86-64. The packaged `licenses/guest-sources.json` records the exact downloads and SHA-256 values. The builder in `scripts/build_guest.py` selects the kernel, initramfs components and filesystem utilities. See the [Alpine source recipes](https://gitlab.alpinelinux.org/alpine/aports/-/tree/3.23-stable), [Linux license rules](https://www.kernel.org/doc/html/latest/process/license-rules.html) and [BusyBox license](https://busybox.net/license.html).
- The development image uses official Rust archives and pinned Alpine packages. The musl images include a C compiler, binutils and development headers pinned in [the toolchain lock](../packaging/devkit-lock.json). The x86-64 game image uses Debian’s compiler with glibc. The optional display and game layers add Xvfb, Mesa and selected Debian packages. The build locks provide the exact package revisions, source package IDs, hashes and license fields where available. Use the corresponding [Rust sources](https://github.com/rust-lang/rust), Alpine source revisions and [Debian source packages](https://sources.debian.org/) when auditing a build. Extracted notices are under `licenses/tools/`.
- The runtime development preset links vendored SQLCipher against the guest’s pinned OpenSSL 3.5 headers and static libraries. The musl image uses Alpine’s `openssl-dev` and `openssl-libs-static`. The GNU image uses Debian’s `libssl-dev` from the [game toolchain lock](../packaging/game-lock.json). The package carries the [Apache 2.0 license](../packaging/licenses/Apache-2.0.txt).
- [Godot Engine 4.7.2](https://github.com/godotengine/godot/tree/4.7.2-stable) is included in the game layer. Its [MIT notice](../packaging/licenses/Godot-4.7.2.txt) and [third-party notices](../packaging/licenses/Godot-4.7.2-third-party.txt) come from that source release. [Blender](https://www.blender.org/about/license/) is optional on Linux x86-64. Keep the notices in its distribution.
- The package includes [GPL v2](../packaging/licenses/GPL-2.0.txt), [GPL v3](../packaging/licenses/GPL-3.0.txt), [LGPL v2.1](../packaging/licenses/LGPL-2.1.txt) and [LGPL v3](../packaging/licenses/LGPL-3.0.txt) texts for applicable software. The generated inventory supports a local build audit. It is not a corresponding source archive for redistribution.
- [Firecracker and its jailer](https://github.com/firecracker-microvm/firecracker) are installed independently by a Linux administrator. The Linux host also supplies the kernel, KVM, systemd and Bubblewrap.

## Original artwork and project assets

The application icon, portrait components and [Bayline Shelter example](../examples/station/README.md) were drawn or authored for Kithrail. The modular portraits are generated from the paths and palettes in `crates/avatar`. No CHARAT parts or VRoid assets are included.

Projects used with Kithrail belong to their respective rights holders. The pilot specification references repositories, versions and tool recipes. Its examples do not grant rights to publish, redistribute or train on the repositories or assets. Honor all source restrictions, managed-export metadata and release rules.
