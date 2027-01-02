# Run the network and recovery trial

Use three to eight trusted computers on a private network that allows direct UDP connections. Start with a short rehearsal before the week-long test. Run one copy per machine. Each computer needs the trusted Kithrail daemon, Python 3.11 or newer, and `scripts/fleet_soak.py` and `scripts/soak.py` from the same revision. Keep each terminal open and use a private system-drive temporary directory.

Each participant runs a separate daemon with a new test key. The script creates disposable projects with no repositories. It will stop if an account, binding, job, execution grant or publication setting appears. It interrupts only the daemon it launched. It does not ask for SSH, a working checkout, an existing identity or a provider login.

## Check the setup on one computer

Run these commands from the source directory. Set `BIN` to the program directory on this computer.

```sh
BIN="$HOME/Applications/Kithrail.app/Contents/MacOS"
python3 -B scripts/test_fleet.py --binary "$BIN/kithraild"
python3 -B scripts/fleet_soak.py local --binary "$BIN/kithraild" --seconds 120 --interval 2 --disrupt-every 6
```

On Linux the default is `BIN="$HOME/.local/opt/kithrail/bin"`. The first command rehearses the public card and sealed invitation exchange. The second creates three simultaneous writers and compares their restored histories. Both commands restrict connections to loopback and check the setting again after every restart.

To practice the owner and peer prompts yourself on one computer, add `--loopback` to each terminal's command. This also works for the development exercise. The final records keep `local_rehearsal` set to true even in separate terminals. Use the owner and peer commands on separate computers without that flag for a network trial.

### Rehearse a rolling upgrade

Use two trusted local binaries on macOS or Linux. Point `OLD_BIN` at the directory containing a 0.1.14 or 0.1.15 daemon and `BIN` at 0.1.16. The test creates three new identities under the system temporary directory. It never opens an installed profile.

```sh
python3 -B scripts/verify_peer_upgrade.py --previous "$OLD_BIN/kithraild" --current "$BIN/kithraild"
```

All three peers pause before the first upgrade. Each changes versions in turn while both versions exchange signed decisions. The older daemon verifies its encrypted rollback copy. The rehearsal checks both pause scopes, signed confirmations in every direction, operator policy rotation while paused and recovery after abruptly stopping all three peers. A second project remains visible only on the owner.

### Check simultaneous restarts

For a short local test of stale connections, run the following command from the same directory.

```sh
python3 -B scripts/verify_peer_restart.py --binary "$BIN/kithraild"
```

Three disposable writers preload 64 decisions each. In each of six rounds, every writer submits a decision, crashes its own daemon immediately after acknowledgement, restarts and writes another. The first round interrupts all three together. Later rounds stagger the outages by up to three seconds, so an exchange can lose its peer between messages. The trial compares each writer’s original values with all three histories and restores each database offline.

Each `restarted` line reports time from the synchronized start of the round in `elapsed`. The `catchup` timer starts once every writer has acknowledged its post-restart decision. Check for a final `restart_verified` line with 228 notes, 18 restarts and three restores. The `observed_recoveries` count samples completed retries at convergence. Some connections may still be in flight and some runs may need no retries.

For a larger comparison, add `--initial 2016` and reserve a quiet window. This uses 6,084 signed decisions and can keep several CPU cores busy for minutes. Runs use new keys and test data, so compare timings and counts between runs. Compare digests only within a single run. The restart test has no seven-day duration and reports its results separately from the network trial.

### Compare synchronization costs

On macOS or Linux, use the same machine, build profile and timing for each local run. Let one run finish before starting the next. Keep the combined output in a new private directory on the system drive.

```sh
RUN=$(mktemp -d "$TMPDIR/kr-cpu.XXXXXXXX") || exit 1
python3 -B scripts/fleet_soak.py local --binary "$BIN/kithraild" --size 8 \
  --seconds 120 --interval 15 --disrupt-every 8 --measure-cpu > "$RUN/sync.log" &&
python3 -B scripts/verify_team_results.py --kind sync --local --minimum-seconds 120 \
  --require-binary "$BIN/kithraild" --require-cpu "$RUN/sync.log"
```

The final `local_cpu` line reports cumulative user and system CPU time from test children through shutdown, including pairing, restarts, backup and restore. It excludes the Python driver and unrelated applications. One mean core corresponds to one second of CPU time per second of elapsed time. Compare CPU milliseconds per signed decision only across equivalent runs with all receipts verified. A local run cannot measure the cost of a physical network.

The verifier checks that this line follows every restore, matches all daemon hashes and covers the full write and catch-up periods. It recalculates both rates using the number of decisions in the verified histories. With `--require-cpu`, a missing measurement or one without the matching run ID fails verification. Older logs with a CPU summary but no ID can still be checked without that flag. They report `local_cpu.run_matched` as false. Logs with no measurement return `null` for `local_cpu`. Remove the private log and directory when you finish comparing the runs.

On one Apple Silicon Mac, six consecutive trials used the command above with a 240-second catch-up deadline and a 512 MiB ceiling per profile. The two daemon builds ran in the order A, B, B, A, A, B. Each trial delivered the same 64 signed decisions to all eight local peers, forced eight restarts and verified eight offline restores. Each trial created its own keys and history.

| Daemon | CPU seconds per trial | Median CPU seconds |
| --- | --- | --- |
| A · [Project-wide notifications](https://github.com/KithrailLabs/kithrail/commit/9bdf52e) | 246.73, 223.98, 231.09 | 231.09 |
| B · [Targeted notifications](https://github.com/KithrailLabs/kithrail/commit/86e218d) | 154.86, 159.58, 159.12 | 159.12 |

The median fell by 31% for this workload. An incoming hint now prompts a pull from its enrolled sender. Periodic checks still visit the full project to recover missed records. Elapsed times for all six trials were between 169 and 174 seconds, including the fixed 120-second writing window. These timings apply to unoptimized builds and loopback connections.

### Check many projects on the same computers

Run this in a quiet window with an absolute path to the local daemon. The script starts three disposable profiles on loopback. It checks simultaneous pairing, periodic synchronization, decision recovery after forced restarts, and isolation of an owner-only project. No providers or project checkouts are needed.

```sh
python3 -B scripts/verify_multiproject.py --binary "$BIN/kithraild" --projects 36 --restart-every 12
```

A successful run ends with `converged` set to true, 72 shared decisions, and six daemon restarts. The burst time starts after the last decision is submitted. This check complements the [longer work exercise](#repeat-the-exercise-and-compare-results).

### Interrupt a private Ethernet segment

Use [the virtual LAN rehearsal](../scripts/verify_peer_lan.py) to test the normal peer protocol on three separate Linux kernels. These are trusted test devices. Each runs an unprivileged daemon with a new identity, a 192 MiB temporary profile volume and a private control console. They have no project checkouts, provider accounts, execution grants, forwarded ports or host mounts. Their Ethernet segment has no uplink. Development tasks still use the separate networkless guest image.

Use a quiet ARM64 Mac with hardware virtualization, Python 3.11 or newer, QEMU, 7-Zip and bsdtar. The native Linux path needs KVM. Use a private directory on the system drive for `CARGO_TARGET_DIR` and `TMPDIR`. Keep the temporary path short enough for Unix socket names. Set `CACHE` to the image cache with the Alpine 3.23.8 virt ISO and minirootfs for the selected architecture. The runner checks both files against the [pinned image digests](../scripts/build_guest.py) before extraction. It does not download files.

Build trusted static executables for the host's Linux architecture. The following ARM64 example requires the Rust musl target, a matching C compiler, archiver and linker, and the build tools for vendored OpenSSL. On x86-64 Linux use `x86_64-unknown-linux-musl` for `TARGET`.

```sh
TARGET=aarch64-unknown-linux-musl
cargo build --locked --release --target "$TARGET" -p kithraild
cargo build --locked --release --target "$TARGET" -p kithrail-guest --example lan_peer
BIN="$CARGO_TARGET_DIR/$TARGET/release"
python3 -B scripts/verify_peer_lan.py --linux "$BIN/kithraild" \
  --bridge "$BIN/examples/lan_peer" --cache "$CACHE" --rounds 96
```

Each contributor starts with only the owner’s contact ticket. The contributors must discover each other, then exchange decisions while the owner is cut off. Each round isolates one port in turn, takes a different signed note from each device and kills the isolated daemon. It must recover from local storage before the link returns. All three compare their decision digests within 60 seconds. The first round also checks signed pause and resume. At the end, the runner reads the complete ordered history, revokes one contributor while offline and checks its old ticket, reads and writes after a restart. These operations must fail for lack of a grant. A second project between the same devices must still allow writes in both directions. A third, owner-only project stays private.

The default switch drops frames while each interface still reports a connection. It requires traffic to hit every partition, records incoming and outgoing drops, and never writes packet contents to disk. A passing 96-round run ends with 97 partitions, 97 restarts, 290 decisions and three decisions in the second shared project. Use `--fault carrier` to test a disconnected cable instead. That mode verifies every virtual link transition inside Linux and stops if the emulated interface fails to respond. A monitor acknowledgement alone cannot satisfy the check.

On ARM64, optionally supply `--x86-linux` and `--x86-bridge` with matching x86-64 builds. Include the pinned x86-64 Alpine files and install QEMU's x86 system emulator. Only the last contributor uses CPU emulation. It gets one virtual CPU on a Q35 machine, with a private virtual Ethernet interface, a serial control channel and an entropy device. On the test Mac a translated microvm could stop before Linux calibrated its clock. Native guests keep two virtual CPUs. Measured recovery times include emulation overhead. All these tests share a physical host. Use separate machines for real network and power interruptions.

## Check three computers

Use the same timing and size options on every computer. For the default seven-day trial, omit `--seconds`, `--interval` and `--disrupt-every` everywhere. Use `--size N` everywhere for more than three computers.

If the private network requires a fixed UDP port, add `--peer-port 45220` to the `owner` or `peer` command on that computer. Choose an approved free port from 1024 through 65535. Each host can use a different port. Check that the other trial computers can reach it over the approved network. The daemon uses that port again on restart and stops if it cannot bind it. Without the option the daemon chooses ports automatically. Both trial scripts reject this option with `local` or `--loopback`.

On one computer, start the test owner.

```sh
python3 -B scripts/fleet_soak.py owner --binary "$BIN/kithraild" --seconds 120 --interval 2 --disrupt-every 6
```

Copy the disposable owner fingerprint from the terminal. Verify all 64 characters directly with each participant through a trusted channel. On each other computer, replace `OWNER_FINGERPRINT` below with that value.

```sh
python3 -B scripts/fleet_soak.py peer --binary "$BIN/kithraild" --owner-id OWNER_FINGERPRINT --seconds 120 --interval 2 --disrupt-every 6
```

1. Each peer sends its single public card line to the owner. Paste each line at the owner's prompt. Verify each peer fingerprint before passing on its invitation.
2. After collecting the cards, the owner terminal prints an `enrollment` line and a separate `.invite` path for each device. Tell everyone the owner's `local_hello_by_utc` cutoff. Transfer only the intended recipient's file through a trusted channel and leave time for all peers to connect before that cutoff. The filename identifies the recipient. A contact ticket may disclose network addresses. Never share a profile folder, device seed or backup.
3. Each peer types the path to its own received file. Remove transferred copies once pairing finishes. The originating test files are deleted with the temporary profiles.
4. Confirm that all terminals report `paired` with the same run ID and distinct indices. No transfer channel is needed after this point. The signed test messages, history and contact tickets travel between enrolled daemons.

On separate computers both trials allow one hour for initial enrollment through the first exchange of signed `hello` messages. The owner's timer starts before project creation. Each peer starts its own timer when submitting its invitation. A later local cutoff cannot extend the owner's wait or the validity of a signed invitation. If setup times out, stop every trial driver and start again with fresh identities. The paired acknowledgements and subsequent phases use the ordinary `--deadline`. Local and `--loopback` rehearsals use that deadline throughout and omit the enrollment line.

## What a pass means

The default trial lasts 604,800 seconds. Each participant writes every five minutes. It crashes its own test daemon every 12 writes, staggered across participants. Every writer records a private sequence of random test values. After synchronization, each computer checks for missing or duplicated positions in every sequence, restores its own encrypted backup offline and compares the ordered history and signed decision IDs. Each writer also signs a message with the digest of its original inputs. All participants compare those digests to the recovered values. A record lost on every device cannot be hidden by an extra write from another computer. The default local profile ceiling is 1,024 MiB including the backup and restored profile. After enrollment the trial allows up to 1,800 seconds for each synchronization barrier. An interruption of the Python runner ends that participant's trial. Use Control-C in each terminal to cancel.

Keep the final JSON lines from every computer. Require `result` equal to `passed`, the same run ID and `decisions_sha256`, distinct indices, and `restored` equal to `true` on every participant. With default timings, each of three computers should report 6,048 decisions, `verified_writers` equal to 3 and `writes_per_participant` equal to 2,016. `restart_seconds` measures the longest local service restart including simulated downtime. `final_sync_seconds` measures the wait after the write window. `worst_round_lag` measures the largest gap between the expected round count and locally visible decisions. `peak_bytes` records the largest sampled logical profile size.

When final synchronization takes at least two seconds, the script emits `catchup` lines roughly every five seconds until it finishes. `missing` is the decision count still outstanding. `pulling` counts active links to this project, and `busy_seconds` is the longest continuous period of activity on one of them. `longest_last_ms` measures the longest of the most recent completed pulls. `failed` counts links whose last pull failed. Where available, `reconnects` counts completed pulls that recovered on a new connection before artifact transfer. **Resources → Peer status** shows the same count per peer for the selected project. The script also emits a final sample if there was such a recovery, even when the wait was short. These samples omit network addresses, failure messages and decision content. A restart clears the daemon’s local counters. Keep the final receipts even if no sample appears.

Two people joining a project at once can change membership halfway through a sync. If both devices still have access, Kithrail can start over once with a fresh inventory. Both sides check membership again. This shares the single retry allowed for a stalled connection. A refusal ends the exchange. After artifact transfer starts, any interruption waits for a separate sync with its own transfer limit.

Use the matching source version of the verifier to compare the saved results. Provide one plain UTF-8 log per participant in any order. Only the final JSON lines are required. Keep public device cards and sealed invitations out of the logs you share.

```sh
python3 -B scripts/verify_team_results.py --kind sync --require-release 0.1.16 --minimum-seconds 604800 owner.log peer-a.log peer-b.log
```

For a shorter local rehearsal, use `--kind sync --local` with a single combined log and set `--minimum-seconds` to the chosen duration. The verifier checks the shared schedule, writer identities and counts, decision digest, per-device restart timing, profile limits and restore results. It cannot authenticate a text file or determine whether devices ran on separate computers.

Each participant’s signed pairing message includes the platform, architecture, daemon release and SHA-256 of its test daemon. The trial compares a digest of that ordered list on every peer. The local test checks the executable before a forced restart and the version and executable again when the daemon returns. Version and hash records contain no installation path. Use the current scripts together across the trial.

The offline verifier reports each daemon hash and the shared `builds_sha256`. Use `--require-release 0.1.16` to require that version throughout the run. Different commits and signatures can share that version. Add `--require-binary "$BIN/kithraild"` for a single build on every participant. For a mixed fleet, repeat the flag once per participant in index order, starting at zero. Log file order is independent. For a work trial, supply the author, validator and reviewer binaries in that order. The verifier hashes the ordinary files you supply without running them. `binaries_checked` is true only when the check was requested and every participant matched. These checks cannot authenticate a text log, establish hardware identity or measure what a compromised process actually executed. For older logs without build information, omit both build requirements. The verifier reports a null build digest and rejects partial or inconsistent coverage.

Record the hardware, start and end times, and any manual disruptions separately. A local rehearsal can validate the protocol. The release test also requires real separate computers, sustained development work, budget checks, isolation qualification and independent review of results. See the [verification record](verification.md).

## Try a coding task on three computers

Use `scripts/team_trial.py` from the source build for a separate development test. Keep `team_series.py`, `fleet_soak.py`, `soak.py` and `verify_install.py` from the same build in that folder. The three trusted operators need the same Kithrail build, private VM support, and the Python guest toolchain. The owner also needs `/usr/bin/git`. Use AC power, a private network with direct UDP connectivity and a temporary directory on each system drive.

The trial creates three new test identities. Each operator's device checks the signed project against its own built-in Valley Express example before granting execution. Peer grants last one day. The invitation files last an hour. The trial uses no real project, provider account or hosted repository. Each device can inspect the inputs it receives.

| Computer | Role | Local models for the coding run |
| --- | --- | --- |
| Owner | Classify the objective, propose code and verify the resulting Git bundle | Qwen3 0.6B Q8 and Qwen2.5 Coder 1.5B Q4 |
| First peer | Validate the proposal and independently review it | Qwen3 1.7B Q8 |
| Second peer | Independently review it | Qwen3 4B Q4 |

### Check VM access first

Run the first command on the owner. Set `BIN` on each computer as above. Use the [same fixed-port option, enrollment deadline and private exchange](#check-three-computers) as in the network test. The order matters. Paste the validator's card first. Use the other two commands on their respective peers, replacing `OWNER_FINGERPRINT` with the full owner fingerprint verified out of band.

```sh
python3 -B scripts/team_trial.py owner --binary "$BIN/kithraild"
python3 -B scripts/team_trial.py peer --binary "$BIN/kithraild" --owner-id OWNER_FINGERPRINT --role validator
python3 -B scripts/team_trial.py peer --binary "$BIN/kithraild" --owner-id OWNER_FINGERPRINT --role reviewer
```

This preflight loads no models. Each machine should reproduce the initial failed boarding assertion in a separate guest. A missing interpreter, a skipped test or a VM boot failure stops the trial. All three terminals should report `original_reproduced` and agree on the run ID.

Before each baseline, including the final check of the adopted change, the driver waits for 15 seconds of available guest capacity within the phase deadline. A busy sample restarts that interval. The explicit baseline can run while you use the computer. The driver respects CPU cooldown and the guest memory reserve even when a model is waiting for inactivity. An interrupted baseline fails the exercise without an automatic retry.

### Run the development exercise

Start again with fresh identities and invitations. Add `--work` on each computer. If a computer is missing a bundled model, supply `--weights /absolute/path/to/models` on that computer, with the licensed GGUF files under their original filenames. The test uses the [offline import](operations.md#carry-a-model-to-an-offline-peer) into its own temporary profile. It does not download models. Grant `--while-active` separately on each device that may generate text during computer use. Otherwise the normal idle threshold applies. The default phase deadline is 40 minutes. Use `--deadline SECONDS` for slower nodes.

A passing run requires three different proof objects, two approving reviewers on separate peers, agreement on the evidence digest, a local Git bundle containing only the boarding change, and a passing test on the new revision. Compare the three final JSON lines. Require `result` equal to `passed`, three distinct roles, and matching `run`, `candidate`, `revision` and `evidence_sha256`. Keep these lines as the trial record. Temporary test profiles, keys and bundle are discarded. Remove any invitation copies that you transferred.

For a rehearsal on a single computer, use the commands below. The first exercises three interactive terminal sessions with an automated card exchange. The second schedules the four local models in stages so three daemons do not all load models at once. Single-computer results do not qualify a physical peer network.

```sh
python3 -B scripts/test_fleet.py --team --binary "$BIN/kithraild"
python3 -B scripts/team_trial.py local --binary "$BIN/kithraild" --work --while-active
```

On a phase timeout in `local` mode, look for `Local peer observations` on standard error. Indices 0, 1 and 2 correspond to the owner, validator and reviewer. The entry with `reported_timeout` set to true identifies the first timeout reported by the driver. Check each peer’s `phase`, `cycle`, `dwell_ms` and `job_ms` through its last recorded `through_ms`. A null `wait` means there was no recorded wait. Jobs can overlap a hold, and an ungated interval alone does not prove progress. Keep diagnostics separate from the standard output used for verification.

### Repeat the exercise and compare results

Use dedicated test devices and the same release candidate on each. Keep each operator’s **standard output** in a new, private log on the system drive. Do not save typed answers or invitation text. Use `set -o pipefail` and append `| tee "$RUN/owner.log"` to the owner command with the corresponding private filenames on the other machines. Use a new `RUN` directory created with `mktemp -d` under `$TMPDIR`. Keep the terminal open. The operator can interrupt the test with Ctrl+C. The participants need a fresh trial after an interruption to the driver.

Add the same options to all three commands for a repeated exercise. Run the preflight first. For a development run, also pass `--work` everywhere.

| Option | Effect |
| --- | --- |
| `--cycles 2` | Run two fresh projects. Each one has its own invitation, scope check, agents, checks and result. |
| `--interval 600` | Wait at least ten minutes between starts. Never overlap rounds. |
| `--restart-every 1` | After each round, stop work, detach the project, kill each disposable daemon and require the previous result to survive a restart. |
| `--max-mib 8192` | Stop if a sample of the temporary profile and trial files exceeds 8 GiB. This diagnostic ceiling is sampled. Private VM limits and free disk checks still apply. |

The first round requires the manual fingerprint and invitation checks. Each later round accepts a fresh sealed invitation in a direct message from the verified owner. Only the same three identities in the same roles may continue. No project, invitation or role hint from another sender can extend the trial. Each round repeats the local comparison with the embedded fixture. Each device retains its own foreground, disk and model settings.

Compare the three logs on one trusted machine. These files include public test identifiers, platform names, aggregate resource usage and evidence digests. Exchange them privately. Each operator should confirm the final `series_sha256` directly.

```sh
python3 -B scripts/verify_team_results.py --kind preflight --require-release 0.1.16 \
  "$RUN/owner.log" "$RUN/validator.log" "$RUN/reviewer.log"
```

Use `--kind work --require-release 0.1.16 --require-decisions` for a current development run. Omit `--require-decisions` only when reading an older log without the decision receipts. With a current package, every participant waits for both the plan and acceptance decision to arrive. Each participant independently rechecks all three protected reports against the recorded proposal and command settings, including after restart. They check the task and signed action links and verify that the acceptance cites exactly the patch, validator report and both reviewer reports. After all three devices agree, the trial removes its local grant. The dashboard stops treating that project as an enrolled example. The trial compares the recorded commit to the original input revision and agreed result, checks that the remaining specification is identical and verifies that execution stayed disabled. A restart must preserve those records. The resulting `decision_sha256` covers both explanations, including the evidence links. For a current development run, check that `decision_cycles` equals `cycles`. Older logs with validation reports alone show zero decision cycles. Preflights do not create decisions.

The verifier checks all rounds, the device order, fresh project IDs, evidence digests, review counts, timings and restart records. It sums project outcomes once and adds the three separate local token reports. Use `--local` with one combined log only for a single-computer rehearsal.

Check `calls_with_usage` against `usage_totals.calls`. If even one call lacks a count, `tokens_per_acceptance` is null. The verifier lists the affected rounds under `cycles_with_missing_usage`. The older `reported_tokens_per_acceptance` field remains a lower bound in that case. Keep partial totals out of efficiency comparisons. These numbers measure model input and output. They never authorize spending or determine rewards.

For each round, the verifier takes the longest duration measured by any participant. It reports the median, nearest-rank 95th percentile and maximum under `round_seconds`. This avoids comparing clocks or counting the same work three times. Each actual daemon restart is a separate sample in `restart_seconds`. With no scheduled restarts the summary is null.

For seven days of repeated development exercises, use `--work --cycles 29 --interval 21600 --restart-every 4` on each computer. Add `--minimum-seconds 604800` to the verifier. The per-device `measured_seconds` span runs from the start of the first cycle through the end of the last. Waiting for confirmation after the final cycle does not extend this span. The earliest start of round 29 is seven days after round 1. Check available disk, duration and the ordinary preflight on each computer before starting. Keep all participating computers powered and allow an adequate phase deadline. Record real network outages, independent hardware and package hashes separately. The text verifier checks consistency. It cannot authenticate edited logs or prove that the devices are physically separate. Repeating a single known defect also cannot establish quality on broader project work. Run the separate network test, representative objectives and [release checks](verification.md#stable-release-gates).
