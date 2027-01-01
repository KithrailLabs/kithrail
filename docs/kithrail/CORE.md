# Core identity, optional rewards and recovery

Updated 2026-12-29 for the private 0.1.16 source build. Core runs without Kithrail Network, a wallet, blockchain synchronization or a permanently online coordinator. All wallets, funds and chains in these exercises must be disposable and private. This build has no independent financial audit.

To try Kithrail on its own code, [check the package](../operations.md#verify-a-private-core-package-before-launch), [connect a Git checkout](../operations.md#use-kithrail-on-its-own-source) and [queue an objective](../continuous-work.md#start-work). The first local test can use only protected files and the isolated guest. Review [provider access](../operations.md#authorized-providers) before enabling a hosted model.

| Goal | Where to start |
| --- | --- |
| Keep work running on your computers | [Device identity](#device-identity-and-authority), [hardware limits](#owner-resource-controls) and [remote stop](#supervise-another-computer-you-control) |
| Let the team propose its next task | [Maintenance](../continuous-work.md#let-agents-suggest-the-next-improvement), [model evidence](#model-evidence) and [project updates](../continuous-work.md#catch-up-across-projects) |
| Try voluntary or rewarded work | [Local scheduling](#optional-local-work-scheduler), [private handoff](#share-one-reviewed-outcome-privately) and [model comparisons](#commission-a-local-model-comparison) |
| Independently check a build | [Passing evidence and open gates](#evidence-and-remaining-gates), [repeat the checks](#reproducible-checks), [verify the installation](#verify-a-private-installation) and [restore a backup](../operations.md#backup-and-recovery) |

## Start with an isolated test profile

Use the [native build instructions](../operations.md#build-from-source) for a matched guest, worker, daemon and desktop. A daemon-only build uses `cargo build --locked -p kithraild`. Keep its target directory outside the checkout. A development project requires a compatible guest even when using an external provider. The daemon refuses unisolated execution.

For an independent headless session, use a new temporary directory, owner-only permissions and an independent test recovery key. The key file belongs outside the project, backups and guest inputs. On Windows use the per-user protected installation.

In the first terminal, replace `CORE_BIN` with the absolute path to `kithraild` in your [selected installation](../operations.md) or trusted build. Leave the service running. Offline mode disables peer transport. Provider and download permissions are separate.

```sh
set -eu
umask 077
CORE_BIN='/absolute/path/to/kithraild'
test -x "$CORE_BIN"
PRIVATE="$(mktemp -d "${TMPDIR:-/tmp}/kr-core.XXXXXXXX")"
export KITHRAIL_HOME="$PRIVATE/node"
export KITHRAIL_KEY_FILE="$PRIVATE/headless.key"
printf 'Core executable %s\nPrivate directory %s\n' "$CORE_BIN" "$PRIVATE"
"$CORE_BIN" serve --offline
```

In the second terminal, replace both example paths with the values printed above. Use this setup for each new Core terminal in the same exercise. The commands below target the running profile, regardless of the current working directory. Keep the key file on this device.

```sh
set -eu
umask 077
CORE_BIN='/absolute/path/to/kithraild'
PRIVATE='/absolute/path/to/kr-core.directory'
test -x "$CORE_BIN"
test -d "$PRIVATE/node"
export PATH="$(dirname "$CORE_BIN"):$PATH"
export KITHRAIL_HOME="$PRIVATE/node"
export KITHRAIL_KEY_FILE="$PRIVATE/headless.key"
"$CORE_BIN" rewards status
```

**To work without a wallet**, confirm the new profile reports `unanswered` before choosing **No**. Skip the following commands for an existing profile. Disabling an active rewards session removes its wallet association and grants.

```sh
"$CORE_BIN" --home "$KITHRAIL_HOME" rewards disable
"$CORE_BIN" --home "$KITHRAIL_HOME" rewards status
```

Confirm `disabled` and continue with ordinary work or [personal or volunteer scheduling](#optional-local-work-scheduler). You can skip Network, Farming and wallet setup entirely. For peer trials restart the same daemon without `--offline` and enroll only the intended peers using the [pairing procedure](../operations.md#connect-a-second-device). The encrypted store, including the local consent record, belongs to this daemon. The desktop can close without stopping permitted background jobs. Use the dashboard emergency stop or `kithraild stop` when work must cease.

### Open the same profile on the desktop

On a graphical host, leave the daemon running. After making your rewards choice, launch the matching desktop executable from the second terminal with the same exported `KITHRAIL_HOME` and `KITHRAIL_KEY_FILE`. A Dock or applications menu shortcut can open your default profile instead. Headless installations can continue using the CLI.

```sh
test -d "${KITHRAIL_HOME:?}"
test -f "${KITHRAIL_KEY_FILE:?}"
"$CORE_BIN" machine
DESKTOP="$(dirname "$CORE_BIN")/kithrail-desktop"
if [ "$(uname -s)" = Darwin ] && [ ! -x "$DESKTOP" ]; then DESKTOP="$(dirname "$CORE_BIN")/Kithrail"; fi
test -x "$DESKTOP"
"$DESKTOP"
```

In **Control center → Device ID**, compare the full public ID with `id` from `machine`. Check that **KITH rewards** matches the terminal status. If the ID differs or the first-time rewards prompt unexpectedly returns, close the window and check the profile paths before pairing a wallet or granting work.

## Device identity and authority

- `kithraild machine` shows the four-word display name, full ID, capabilities, last change and an `expected` revision. Compare full public keys during enrollment. Display names are short, may collide and give no authority. New labels use four sets of 64 distinct words (16,777,216 combinations). A software update leaves the stored label unchanged.
- Observation uses normalized architecture, CPU vendor, model and core counts, RAM, available GPU configuration and physical network hints. The owner may opt into a boot volume comparison with `kithraild machine --track-volume true --expected "$REVISION"`. Device-specific inputs are compared as private keyed commitments. Missing sensors remain unknown. No raw serial, network identifier or volume ID goes into project history or wallet messages.
- Memory, disk and network changes preserve the node name and ID. Hardware changes invalidate stale benchmark conditions. Changing an accelerator model changes the identity context for work tied to it. A changed host signal, CPU architecture, vendor or processor model requires owner review. Inspect changes before `kithraild machine --confirm "$REVISION"`. Re-enable approved settings and pair a test wallet again only if wanted. Confirmation does not restore old authority.
- Hardware recognition can be incomplete or spoofed. A recovered device key proves possession of that key. If a key is lost or copied, revoke the old device from the project, rotate project access and replace the key before enrollment. Previously delivered data can remain on a removed computer.
- The first successful profile chooses a full name, presentation, appearance and personality. Older signed profiles can omit personality, preserving their original signatures. The stable record is separate from a temporary inference process or guest. Provider account, model version, weight digest, quantization and defining hardware are checked when those signals are available. A different identity starts with no personal track record. A credential refresh under the same verified account can retain the agent.
- To change providers, first revoke the existing connection. Codex compares its available user and workspace identifiers. Claude Code uses the owner’s dedicated client profile. [Cursor sign-in](../operations.md#cursor-browser-sign-in) uses a personal SDK key with explicit expiry. Credential renewal verifies the same user before replacement. Local commitments keep provider identifiers out of project records. Network credentials are never passed to a task. If a provider exposes no stable identifier, Core cannot detect every out-of-band replacement under the same alias. Explicit withdrawal and re-enrollment remain necessary in that case. Use only authorized provider routes. Read the [provider requirements](../operations.md#authorized-providers) before connecting any account.

Inspect the local agent first. Use the revision shown for one change, then inspect again. Pausing preserves its history. Retirement is permanent and signed. Historical contributions remain attributable. An operator must authorize destruction of any associated network asset separately.

```sh
kithraild agent "$PROJECT" "$AGENT"
kithraild agent "$PROJECT" "$AGENT" --action pause --expected "$AGENT_REVISION"
```

The other actions are `resume` and `retire`. Do not use retirement for a temporary interruption.

Withdrawal also retires the identities tied to the account. Discovery then reports the affected models under `introductions` and `requires_enrollment`. Reconnect them through provider setup. A standalone profile receipt for the old generation cannot create its replacement. Outstanding reservations and measured usage survive withdrawal. This protection includes dormant personal introductions without a project assignment. On upgrade, local usage records identify their original billing alias without copying that alias into team history.

## Owner resource controls

The team recommendation in `kithraild scope "$PROJECT"` includes `local_team.free_disk_mib` for this computer. A missing reading is reported as `null`. When an eligible model would exceed the remaining space, the recommendation explains how much room the smallest download needs in addition to the private VM and free-space reserve. A cached model needs no download. Neither the recommendation nor a denied enrollment enables work. Check the name and license, then grant a one-time transfer limit only if you want to fetch the weights.

A provider with only reserved allowance left can still cover directed planning, implementation and review within its grants. Assistance and autonomous discovery need general allowance. The dashboard keeps those gaps visible until eligible capacity returns. Inspecting the recommendation leaves reservations in place.

`kithraild resources` returns the current limits, revision, consumed and remaining watt-seconds, UTC reset, recent peer payload and compute availability. Set a measured upper bound on the entire machine's power, then choose the daily allowance and aggregate transfer ceiling. These sample values are illustrative.

```sh
kithraild resources --expected "$REVISION" --watts 240 --daily-wh 40 --peer-mib-per-minute 64
```

The meter reserves 15-second intervals at the declared maximum with a three-second stop margin. Concurrent jobs share an interval. Editing limits, cancelling or restarting does not refund prepaid capacity. Use `--no-power-limit` and `--no-transfer-limit` with a fresh revision to clear limits. This is conservative scheduling with an owner-declared ceiling. It cannot measure wall power directly or limit unrelated host applications. The rolling 60-second transfer limit covers protocol payloads across projects, including artifacts. Transport overhead, retransmission and unrelated applications require separate OS network controls. If a clock change puts a recorded transfer or electricity day in the future, `payload_clock_hold` or `power_clock_hold` identifies the affected budget. Correct the system clock. A paused peer meter reports zero available bytes while it waits. Check **Resources → Peer status** before changing a limit. A file larger than the whole minute cannot fit, while a file waiting on earlier charges retries automatically.

CPU, GPU, memory, disk pressure, thermal readings, AC power, idle time, schedules and concurrency controls still apply. A permission change or renewed activity interrupts eligible work and preserves available checkpoints. Destructive publication, extra spending and uncapped provider routes each require separate authority.

During repeated CPU or GPU interruptions, a local introduction yields its slot to ready jobs. A repeat within two minutes delays the affected introduction 45 seconds. On a second interrupted review generation, Core looks for a different eligible local reviewer with the same free billing route and no greater resource requirements. A third interruption while that preference is active delays only the affected reviewer on that candidate. The first delay lasts 45 seconds. Further delays on the same job within 15 minutes last 90 seconds. Normal resource checks still apply when the delay ends. Returning to your computer leaves the interruption count for this scheduling decision unchanged. An interruption never registers a vote.

The local team exercise in `scripts/verify_distributed_team.py` records stage changes and periodic counts for interruptions, resources and pending reviews. It omits model text, project labels and activity messages. Inspect these observations alongside the final signed evidence to distinguish idle, load and approval delays.

For accelerated workers with a GPU usage ceiling below 100%, Core requires a current valid utilization reading from every observed adapter. A missing or invalid value cancels the accelerated worker and releases its warm model. A partial reading cannot clear an existing GPU cooldown. CPU-only and hosted routes still have to pass their own admission checks. The Resources view flags an incomplete sample and Intelligence names the affected models.

On an Apple Silicon host the native resource check returned complete GPU and power status in three samples (0.106 to 7.016 ms). Controlled tests exercised missing and malformed readings and a partial multi-GPU sample. The desktop test saw an explanatory hold and a disabled benchmark action. Two batches of ten simulated returns interrupted a sandboxed CPU worker, one during prompt processing and one after the start of a streamed response. Dispatch stopped within 767 ms and the worker and guest resources were released within 1.08 seconds. All twenty preserved a suspended checkpoint on restart and prevented repeat dispatch. To repeat after setting the approved worker, weights, helper and image variables for a test environment, use

```sh
cargo test --locked -p kithrail-inference --lib -- --ignored --exact monitor::tests::native_resource_sample --nocapture
cargo test --locked -p kithrail-runtime --lib -- --exact tests::missing_gpu_telemetry_suspends_only_the_accelerated_worker
cargo test --locked -p kithrail-runtime --lib -- --ignored tests::resumed_user_preempts_ --nocapture --test-threads=1
```

An already submitted merge can outlive its network reply. The publisher inspects its own recorded pull requests immediately after an error and periodically after a restart. The read-only observer rechecks current authority, policy, revisions, evidence and staged repository order. It can record a verified receipt during CPU pressure. It cannot stage a change or send a merge request. A pause, changed authority, schedule, power or thermal restriction can defer confirmation. New execution and publication still use the full owner limits.

## Supervise another computer you control

Open **Control center → Device supervision** on the computer you intend to supervise. Choose the controller by its full public device ID. A **status** grant lets that controller ask for overall availability and the number of jobs on the shared project. The separate **stop** permission lets it interrupt **every project** on this computer, including farming and setup. The owner must resume locally. The controller cannot start work, change settings, open a shell, inspect private files, use a provider account or access a wallet.

Both devices must be paired, synchronized, active trusted executors and members of the same non-excluded operator group. Verify the full device IDs independently first. The project owner manages this roster under **Project permissions → Review independence**. A roster change requires a paused project with publication disabled. It rotates project keys and invalidates prior candidate approvals. Grouping devices under common control gives them one review seat. It does not grant supervision.

Review the exact duration, controller, target and scope in the operating system dialog. Cancel is the default. **Check remote status** queries the selected peer on demand. It makes no claim that every task is eligible. A fresh signed status can offer **Review remote stop** if the target delegated that permission. Check again after any error or lost response. A stop can succeed before a connection breaks. Neither this status nor unacknowledged requests are queued for broadcast.

For headless use, run the following on the computer you intend to supervise. Use its own profile throughout. The duration is 1 to 10,080 minutes, further limited by both project memberships. The first command is a preview. Review it and repeat with the returned `approval` within five minutes. Omit `--allow-stop` from **both** commands to allow status only.

```sh
kithraild supervise grant --project "$PROJECT" --controller "$CONTROLLER" --minutes 60 --allow-stop
kithraild supervise grant --project "$PROJECT" --controller "$CONTROLLER" --minutes 60 --allow-stop --approve "$APPROVAL"
```

On the controller use its own profile. Check the signed status before requesting a stop. The second command shows the effect of the stop. If intended, use the new `receipt.value.status.approval` within one minute. Each confirmation is bound to the target grant and local configuration. A restart, expiry, change or prior use invalidates it.

```sh
kithraild supervise inspect --project "$PROJECT" --device "$TARGET"
kithraild supervise stop --project "$PROJECT" --device "$TARGET"
kithraild supervise stop --project "$PROJECT" --device "$TARGET" --approve "$STOP_APPROVAL"
```

List or withdraw access locally on the target, even when peers are offline. Use the exact grant ID from the list. An old ID cannot revoke a replacement. The encrypted list retains up to 32 grants and 128 recent local decisions. Expiry, a new project policy or a withdrawn membership invalidate the grant once known at the target. Recovery and host replacement clear it. If a controller is lost, use local revocation immediately and separately remove project access.

```sh
kithraild supervise list
kithraild supervise revoke --project "$PROJECT" --controller "$CONTROLLER" --expected "$GRANT_ID"
```

The direct authenticated peer protocol verifies endpoint, signing key, membership, project policy, request nonce and signed reply. Keep clocks within 30 seconds. The target accepts at most 64 requests per grant in 61 seconds, with four concurrent connections, a 12-second deadline and 4 KiB frames. The peer payload budget applies. Contacts and any relay must already be configured for that project. Processing a stop requires a live daemon. If disconnected, use the target's local emergency stop.

## Would you like to enable KITH rewards?

**No** keeps ordinary work, technical reputation, project history and collaboration. No rewards accrue, no blockchain agent assets are issued, and later enrollment cannot turn earlier volunteer work into earnings. An unanswered first run has no wallet authority.

**Yes** opens the optional pairing flow. Create, connect or restore a disposable wallet in the separate trusted wallet client. Never enter a phrase, private key, vault password or wallet file into Core. Choosing Yes alone does not register any agent, buy credits, distribute earnings or authorize wallet transfers.

**Workspace → Overview** shows the last full settlement hour on the paired private chain. With rewards off the page explains the exclusion and offers setup. The ordinary Organization dashboard is always available. A connected wallet can see network transactions and active agents and compare owned projects with projects it contributes to. The local Kithrail relay must listen on 127.0.0.1 port 8545. No request includes a project name or wallet address. An incomplete hour, service failure or quorum loss cannot authorize settlement. Use the independent wallet to check a payment.

A newly joined project can still be waiting for its first specification even when it has zero pending events. Overview excludes it from the project breakdown while it syncs. Once the specification arrives and pending events clear, the open page refreshes automatically. Only projects with matching activity in the completed hour appear. With an older daemon, use **Refresh** after the first sync.

The command-line equivalent for a private testnet begins below. Use the chain ID from the private network and the intended disposable account. Choose a private directory for new files. The owner may use the same wallet with several devices but must sign a fresh challenge for each.

```sh
kithraild rewards status
kithraild rewards enable
kithraild rewards challenge --chain-id "$CHAIN_ID" --address "$ADDRESS" --output "$PRIVATE/challenge.json"
kithrail-kith wallet pair --vault "$VAULT" --challenge "$PRIVATE/challenge.json" --out "$PRIVATE/response.json"
kithraild rewards pair --response "$PRIVATE/response.json"
kithraild rewards registration --project "$PROJECT" --agent "$AGENT" --output "$PRIVATE/registration.json"
```

The device signs a typed request with a fresh nonce, wallet, device ID and a ten-minute deadline. Use a 48-bit private chain ID with high bits `0x4b4954` and a nonzero 24-bit suffix. Core verifies the [EIP-191](https://eips.ethereum.org/EIPS/eip-191) response with [k256](https://docs.rs/k256/latest/k256/ecdsa/index.html), rejects mismatched, expired or replayed responses and stores only the local activation. The final registration is scoped to one worker and project. `--agent device` selects independent validation or reproduction performed by the device. A device entry is separate from a persistent model agent.

**Already have a deployed contract wallet?** Use **Control center → KITH rewards → Contract wallet**. On the wallet computer, run `kithrail-kith light --home "$LIGHT" contract-wallet profile --owner "$ADDRESS" --key "$PRIVATE/verifier.key" --create --out "$PRIVATE/profile.json"`. Compare the public address, chain, proxy code, implementation and signers independently. The profile carries the deployment commitment and public verifier key. Keep the verifier key file on that computer. Obtain its 64-character pin directly from the trusted computer, never from an unsolicited file. The CLI equivalent for the device is `kithraild rewards contract-challenge --profile "$PRIVATE/profile.json" --expected "$PIN" --output "$PRIVATE/request.json"`.

Use `contract-wallet message` and `contract-wallet confirm` on the trusted computer. Only the resulting verifier response goes back to Core. A supported contract wallet approves the link under its current policy. A separate wallet transaction is required to register a node or agent. A full client can run this flow with `chain --home "$CLIENT"` instead. See the Network workspace's `docs/kithrail/OPERATIONS.md` for the complete pairing procedure and signing commands. Core trusts the explicitly pinned verifier for that decision. Revoke old grants and check the on-chain authority if a signer or verifier is compromised. Losing a signing device cannot change the beneficiary, transfer an identity or erase the project history.

**Optional account view.** On the paired device open **Show wallet balance and earnings**. The separate private light client can export an account statement using its own read-only observer key. Copy its public source directly from the trusted light client, verify the chain ID and fingerprint and then select the signed JSON file. Import it within ten minutes of observation. Never enter a key or a phrase. The CLI equivalent is `kithraild rewards import-statement --source "$SOURCE" --input "$PRIVATE/account.json"`. Use `kithraild rewards status` for the last snapshot. Omit `--source` on subsequent imports. If the old computer is lost or compromised, use `kithraild rewards forget-statement` before trusting a replacement. See `KithrailNetwork/docs/kithrail/OPERATIONS.md` in the Network workspace for the observer commands.

For automatic local updates, first complete that manual pin. In a private Bash or Zsh terminal with both clients installed, set `KITHRAIL_HOME` to the paired Core profile, `LIGHT` to the idle enrolled light client home and `PRIVATE` to the protected directory containing the approved files. The read-only connection has no authority to enroll an observer, transfer funds or authorize work.

```sh
set -o pipefail
: "${KITHRAIL_HOME:?Select the paired Core profile}"
kithrail-kith light --home "$LIGHT" stream-statements \
  --pair "$PRIVATE/response.json" --key "$PRIVATE/view.key" --interval 60 \
  | kithraild --home "$KITHRAIL_HOME" rewards follow-statements
```

Use the same Core home and light observer as the verified import. For a contract wallet add `--contract-pin "$PIN"` to the statement or streaming command. The observer and the contract verifier have different keys. A balance needs no proof permit. Showing private earned amounts requires a fresh read-only authorization from the wallet. A lost quorum leaves the old observation in place until signed updates resume. Ctrl-C stops the reader. Clearing the view removes the pin. If you include a signed `--authorization` on the light client to disclose unclaimed amounts, the stream ends at its expiry.

The light client verifies network proofs. Core verifies that client's signature against the pinned source and active challenge. The view is private to this profile and grants no authority. An undated, missing or expired balance cannot authorize work. Without additional read permission from the wallet, the available reward amount shows **Undisclosed**. With permission the total covers the wallet, while the list includes only the disclosed agents. Recheck the wallet directly before spending. A compromised observer can sign a false display.

**Project-funded pool shares.** Verify the account source first. From that same private light client, use the independently confirmed ticket, distribution and proof pins for the paired wallet. Choose a new output path in a private directory. Repeat `--share` once per ticket, up to 32. A contract wallet requires its separately confirmed `--contract-pin "$PIN"`.

```sh
kithrail-kith pool-settle claim-summary --light "$LIGHT" \
  --network "$NETWORK" --chain-id "$CHAIN_ID" --wallet "$BENEFICIARY" \
  --share "$POOL" "$VAULT" "$TREASURY" "$TICKET" "$ROOT" "$PROOF_PIN" "$OWNER_PROOF" \
  --observer-key "$PRIVATE/view.key" --pairing "$PRIVATE/response.json" \
  --statement-out "$PRIVATE/shares.json"
kithraild --home "$KITHRAIL_HOME" rewards import-pool-statement --input "$PRIVATE/shares.json"
```

Alternatively, select **Import pool shares** on the paired account. Import promptly. The signed selection expires at the original block preview deadline, at most 60 seconds from observation and often much sooner. Check both device clocks and obtain a new observation if the preview expires. The account stream updates account data only. Each pool import replaces the previous selection. An expired selection, or one behind a newer account block, appears as historical. Offline imports cannot detect a loss of quorum in real time.

Outstanding shares are escrow credits. Already claimed shares are prior payments. Excluded tickets add nothing to either total. Keep the file private because it contains project and ticket references. Only the totals and counts appear alongside the wallet, which stays separate from these payments and network rewards. A signed selection cannot claim funds, dispatch paid work or authorize spending. Recheck the individual ticket on a current client before claiming.

Choose **Clear pool view** or run `kithraild --home "$KITHRAIL_HOME" rewards forget-pool-statement` to remove this selection. Forgetting the account source clears both views. Neither action moves funds or changes a claim.

**If saving a request fails**, check the current pairing and grant list before trying again. Core tests whether it can create a private file in the chosen folder before requesting a challenge or registration. Choose an existing, private directory and a new file name. A failure before the request leaves your previous settings in place.

If the CLI or desktop cannot confirm the result after dispatch, the daemon may already have accepted the change. Check `kithraild rewards status` on the same node. A pending challenge can be replaced with a fresh one. Use only the newest response. For a worker, re-export the same project and agent to recover the existing registration, or withdraw an unwanted grant.

To remove a single grant, use `kithraild rewards withdraw --project "$PROJECT" --agent "$AGENT"`. `kithraild rewards disable` stops new earning activity. `kithraild rewards revoke` removes the local pairing. Earned proof remains bound to its original activation and recipient. Revoke compromised network authority separately in a trusted wallet.

### See your agents across devices

The regular **Workforce** tab covers the selected project with no wallet requirement. It lists live local jobs and recent work notices from peers authorized for that project. A peer notice counts for at most 35 seconds without refresh. Local dashboard data older than 15 seconds is marked stale. A reservation, a funded permit and a started attempt after a crash each have different meanings from a current job.

**Private workforce** is a separate read-only view of your own approved devices. For example, three computers with ten registered local agents each can report all thirty agents to the same phone. One local identity working on several projects appears once. A device can report working, validating, reviewing, claimed, blocked, paused, waiting, idle, completed or unconfirmed activity. Task counts show accepted tasks in the objective. They do not estimate time remaining. The account view for the last settlement hour is separate.

Use the eight characters after each name to distinguish agents with the same name on one computer. The desktop hides the last reports when a read fails. While the panel is visible and connected, it retries the status every 20 seconds. A retry only reads the current state. If an approval or block was interrupted, check the result before trying the change again.

1. On each desktop, use **Control center → KITH rewards** to pair the same disposable private test account. The workforce signer currently requires an externally owned account. Opening this panel does not start discovery.
2. Expand **Private workforce**. Use **Save workforce request** and choose an unused JSON filename in a private directory. Compare the full device ID on screen with the one displayed by the separate offline wallet signer.
3. Approve the matching address, chain and device on that signer. Return the sealed JSON approval to this device within five minutes. Choose **Choose sealed approval** after comparing all three values. A new device needs its own approval even after a wallet restore. Never give a recovery phrase, private key or vault to a node or agent.
4. Use [direct networking](../operations.md) on the same trusted private IPv4 network. Mobile devices require a workforce-enabled build, local network permission and a foreground session. Keep clocks synchronized. The first exchange discovers approved device keys. Allow another exchange for activity. Look for the device, last report time, agent stage and last activity. If a device is missing, verify local network access and multicast discovery before approving it again.

The headless equivalent below also works with the private test option enabled and no registered reward grants. Use a new private folder and the [profile variables](#start-with-an-isolated-test-profile) above. Choose an independent decimal private chain ID and the public address of the disposable test wallet. Only the command marked for the wallet computer can read its encrypted test vault.

```sh
# Requesting computer, with the private testnet option enabled
kithraild fleet status
kithraild fleet prepare --output "$PRIVATE/workforce.json"

# Separate offline test wallet, after checking the device code
kithrail-fleet-wallet --chain-id "$CHAIN_ID" --vault "$VAULT" \
  --request "$PRIVATE/workforce.json" --output "$PRIVATE/approval.json"

# Requesting computer, with the returned file and verified public values
kithraild fleet enable --chain-id "$CHAIN_ID" --address "$ADDRESS" \
  --response "$PRIVATE/approval.json"
kithraild fleet status
```

The CLI reports `direct: false` during offline and loopback-only operation. Approval survives an ordinary restart but expires after 30 days. Reports expire after two minutes. Only a device name, agent display names, opaque IDs, project aliases, work states, counts and times are shared. The wallet owner can approve more devices, so include only devices trusted to see that information. Nearby computers can observe the existence of the local service and traffic patterns. Project titles, conversations, files and account credentials stay out of these reports. A workforce approval cannot launch work, grant repository access, sign transactions or spend funds.

Use **Block here** or `kithraild fleet block --id "$DEVICE_ID"` on each sender to exclude a specific peer from future reports under its current approval. Use **Turn off sharing here** or `kithraild fleet disable` to clear the local approval and saved reports. Re-enrollment starts a new local block list. These actions cannot erase earlier copies on other devices. Removing the wallet pairing or disabling rewards also clears local sharing. Restore from backup requires a new approval.

### Share one reviewed outcome privately

Every paid part needs a registration recorded before work starts, current project policy, admissible evidence and an independent roster. To see the role and evidence commitments available from this device, inspect the change first.

```sh
kithraild rewards parts --project "$PROJECT" --candidate "$CANDIDATE"
kithraild rewards handoff --project "$PROJECT" --candidate "$CANDIDATE" \
  --agent "$AGENT" --kind "$KIND" --contribution "$PART" \
  --acknowledge-private --output "$PRIVATE/handoff.json"
kithrail-kith inspect-work --pair "$PRIVATE/response.json" --chain-id "$CHAIN_ID" --handoff "$PRIVATE/handoff.json"
```

The export is an unencrypted private file containing registration, signed receipt and observation. It links public device keys, wallet, operator groups, timestamps and evidence commitments. Protect the file even though it contains no private signing keys, repository text, detailed test results or raw hardware identifiers. The dashboard requires explicit acknowledgement and uses a native chooser. Never upload this bundle to a public explorer or repository.

- The ordinary observation uses `kithrail/objective-observation/v1`. An accepted task requires distinct author, validator and review operators, mandatory checks, evidence and a current policy. A proposal still needs the receiving service's delivery policy before funds may be distributed.
- A bad candidate can be stopped with no replacement. `kithrail/confirmed-regression/v1` recognizes only a verified `found_regression` or `reproduced_regression`. The observing project owner, finder and witness must belong to different operator groups. Neither finder nor witness may be an author. A failed assertion or a negative vote on its own earns nothing. The original failure and a matching private rerun must be present, unchallenged or upheld, and unique.
- To independently confirm one such finding on each of those devices, use `kithraild contribution finding --project "$PROJECT" --candidate "$CANDIDATE" --contribution "$PART" --challenge "$REQUEST" --output "$PRIVATE/observation.json"`. Use the exact request fingerprint supplied by the funding workflow. The resulting observation cannot approve code, authorize publication or represent completion of the objective.
- Operator groups are declared by an authorized project owner. They protect against accidentally counting two agents controlled by the same declared operator. They cannot establish real-world independence against undisclosed collusion. The separate farming verifier must check its own operator roster, scope, disputes, duplicate limits and economic eligibility.

### Commission independent operators privately

The project owner can inspect a private roster request in an owner-only regular file. Verify the displayed network domain, project objective, instruction and policy commitments, operator groups, agent token assignments and expiration against independent records. A volunteer has an explicit null agent. The preview includes all public keys and group relationships. Keep output off public logs.

```sh
kithraild contribution authorize-roster --project "$PROJECT" --objective "$OBJECTIVE" \
  --request "$PRIVATE/roster-request.json"
```

Sign only after checking every row. The single-use confirmation expires within ten minutes. Any changed field or subsequent preview invalidates the prior confirmation.

```sh
kithraild contribution authorize-roster --project "$PROJECT" --objective "$OBJECTIVE" \
  --request "$PRIVATE/roster-request.json" --approve "$APPROVAL" \
  --output "$PRIVATE/roster-owner.json"
```

Core signs only the typed `kithrail/farm-roster-owner/v1` request. A roster may last up to 24 hours and cannot outlive its members. It requires every current group, distinct operator keys and distinct nonempty token identifiers when supplied. A signature does not grant a review seat, attest to token ownership or move funds. The farming verifier must still establish ownership and consent for each operator.

### Commission a local model comparison

`kithraild model-trials show "$PROJECT"` describes the current project policy, available bytes, pauses and signed comparisons. Each evaluator must separately permit local inference, exact public publishers and licenses, a download limit and report sharing. `model-trials set` replaces those local preferences. Review the complete settings and pass `--share-reports` if this disclosure is intended. The optional study uses one authorized citation and an approved objective. A project invitation, public benchmark or farm request alone cannot start it.

On the dashboard, open **Resources → Local model discovery → Study**. Select the objective and participation mode, then pick the private request and exact model citation. Verify the native confirmation, including the transfer ceiling and request commitment. The dashboard cannot supply a path, alter the native confirmation or approve a model on its own. The same panel can display signed results, cancel pending work and save an explicitly authorized measurement. A user without a wallet can run an unpaid comparison.

To inspect a new model before commissioning, use the metadata-only command below. It checks the approved publisher and bases, resolves license texts and citations, and writes only the exact model pin. The command emits the comparison key and source details locally. Variant numbers select among eligible GGUF files on that revision. The example reaches the public Hub, requires a matching local trial policy and downloads no weights.

```sh
kithraild contribution benchmark inspect --project "$PROJECT" \
  --repository Qwen/Qwen2.5-Coder-0.5B-Instruct-GGUF --skill review --variant 2 \
  --output "$PRIVATE/new-pin.json"
```

For a previously reported model, select one of the project’s current targets instead. The independent commissioning process supplies `model-request.json` for that key and the operator roster.

```sh
kithraild contribution benchmark targets --project "$PROJECT"
kithraild contribution benchmark targets --project "$PROJECT" --target "$TARGET_ID" \
  --output "$PRIVATE/pin.json"
kithraild contribution benchmark authorize --project "$PROJECT" --objective "$OBJECTIVE" \
  --request "$PRIVATE/model-request.json" --pin "$PRIVATE/pin.json" --mode volunteer
```

Inspect the exact challenge, device group roster, objective and policy commitments, GGUF revision, license, model size, comparison suite, mode and deadline. The farming request must match its two authorized evaluators and expire in one hour or less. Use `--mode reward` for a device with an active testnet pairing and private `rewards registration --agent device` before measurement. A volunteer needs no wallet. Repeat the same command with `--approve "$APPROVAL"` within ten minutes. This permits one fresh run and consumes the challenge. Each evaluator must inspect and approve independently.

```sh
kithraild contribution benchmark status --project "$PROJECT"
kithraild contribution benchmark export --project "$PROJECT" --challenge "$CHALLENGE" \
  --acknowledge-private --output "$PRIVATE/measurement.json"
kithraild contribution benchmark cancel --project "$PROJECT" --challenge "$CHALLENGE"
```

Wait for `ready` before exporting. The worker checks idle time, power, available resources, project focus, model safety holds and its grant throughout the trial. It can reuse an authorized cached file or charge the existing download allowance before fetching the exact approved weights. It cannot retain new weights or add agents through this command. The project history keeps the signed model comparison and citations. The separate `kithrail/benchmark-observation/v1` export contains hashed source commitments, the private operator roster, coarse hardware and runtime conditions, the six individual results including failed cases, and an optional signed registration commitment. Keep the export and operator relationships private. Disabled rewards cannot convert a paid study to volunteer work. Revoking enrollment, changing the objective, replacing trial permissions, withdrawing or superseding the comparison or allowing approval to expire prevents fresh export. Cancellation stops further authorization and leaves historical evidence intact.

A zero-byte confirmation means cached weights only. An interrupted download remains charged and cannot reuse the challenge. Review a fresh request against the remaining allowance before another transfer. Approval does not change ordinary model discovery settings.

### Optional local work scheduler

The wallet, scheduler and Core are separate programs. A local lease cannot supply a prompt, change permissions, sign a transfer or run shell commands. It selects an already enrolled local worker on a planned objective with current permissions and eligible resources.

| Mode | Wallet | Work terms |
| --- | --- | --- |
| `personal` | No | Work for the owner, without new issuance |
| `volunteer` | No | Explicitly donated work without new issuance |
| `reward` | Active pairing | Registered work eligible for independent reward assessment |
| `funded` | Active pairing | Outside funding must already be reserved. No additional issuance |

The first two modes work without any chain. For paid work, pin only a scheduler whose owner has verified the funding checks. A scheduler signature attests that the external eligibility policy was satisfied. Core cannot independently establish the amount escrowed. Do not hand a signing key to agents or guests.

#### Hold one objective before the first paid permit

If an objective must wait for payment terms, keep **local contribution off** and end any temporary volunteer session before adding it. Pinning a scheduler alone leaves ordinary work eligible. On a shared project, coordinate this step with each participating device owner before submitting the objective. An objective is shared, while the hold applies only on the computer that places it.

On this device, use an assigned project with a current execution node, maintainer or owner role. Choose **Control center → Local scheduler → Hold an objective**. Select its current revision and choose **Eligible for test KITH** (`reward`) or **Prior funding required** (`funded`). Select **Review local hold…**, check the native dialog and choose **Place local hold**. Cancel leaves the objective unchanged. If agent work has already started, wait for it to stop and review the results before trying again. The hold cannot cover past work.

For the terminal equivalent, use the running profile's `KITHRAIL_HOME`. Set `PROJECT` to the assigned project ID. In `kithraild status --project "$PROJECT"`, check `assigned`, `spec_hash` and `view.objectives`. Set `OBJECTIVE` to the outstanding objective ID, `REVISION` to its current positive revision number and `MODE` to `reward` or `funded`.

```sh
kithraild farm hold --project "$PROJECT" --objective "$OBJECTIVE" \
  --revision "$REVISION" --mode "$MODE"
```

The preview has `applied: false`. Compare the device, project, `project_spec`, objective, revision and mode. To approve, set `HOLD_APPROVAL` to this preview’s `approval` and repeat within two minutes. A new hold or scheduler pin preview replaces the previous one.

```sh
kithraild farm hold --project "$PROJECT" --objective "$OBJECTIVE" \
  --revision "$REVISION" --mode "$MODE" --approve "$HOLD_APPROVAL"
kithraild farm status
```

Check `applied: true` and the matching entry under `holds`. After an interruption, check that entry before taking another action. A hold alone requires no wallet, scheduler or funds. It grants no work authority and guarantees no payment. It survives restarts and instruction revisions. Local provider work on this objective waits for a matching permit. Independent checks, other objectives and authorized peers keep their own permissions.

If the objective needs its first task graph, use [the held planning procedure](#replan-a-revised-objective-while-keeping-the-hold) while local contribution is still off. The project must be unpaused to share the plan. After checking the hold and worker registration, review local limits before enabling contribution. Authorize the same mode and inspect the assignment again. Earlier inspections for this objective are stale.

To undo the restriction, first stop any active permit. In **Review hold → Review unpaid work…** confirm **Allow unpaid work** only if willing to resume ordinary work without compensation. The [terminal release procedure](#run-a-separate-foreground-watcher) requires the stopped hold’s current `expected` value. This decision leaves any earlier agreements in place.

#### Inspect and submit a permit

For a paid opportunity, explicitly authorize either `reward` or `funded` and use the same mode on `farm inspect`. Add `--binding "$PRIVATE/binding.json"` to write an owner-only file alongside the ordinary inspection. This separate file links the wallet pairing and agent registration to the exact scheduler, device, agent, project, objective, role, mode and current signed scope. It expires with the local scheduler grant. It contains a wallet address, enrollment signature and private operator identifiers. Keep it out of repositories, prompts and shared folders. Personal and volunteer work reject this option. Changing the grant, withdrawing the registration or revising the objective invalidates outstanding permits when checked on that device.

For commissioned `reward` implementation, add `--objective-witness "$PRIVATE/witness.json"` to `farm inspect --mode reward --kind implement --binding "$PRIVATE/binding.json" ...`. Core recomputes the signed project brief from the current objective, instruction revision, policy and independent operator roster. The witness binds that brief to the exact enrollment, inspected assignment and expiry. The scheduler must compare it with the project owner’s signed brief and the operators’ consents before issuing a permit. Choose a local scheduler grant whose expiry also fits within the owner-approved roster mapping. With an existing mapping, compare the expiry timestamps before joining. An incomplete project history or fewer than four eligible operator groups prevents this export. No objective text is included. Protect the witness like the binding. It authorizes no payment. The optional file is unavailable on review, personal, volunteer and separately funded routes.

For a project-funded implementation or review, run `farm inspect --mode funded --binding "$PRIVATE/binding.json" ...` **before reserving funds**. The CLI checks the current revision for exactly one outstanding task, with no cancelled or blocked tasks, and verifies the independent operator roster. Routine work needs at least four groups. High and reserved risk require at least five. This local check grants no authority and creates no objective witness. Delivery still requires independent evidence and the sponsor’s acceptance.

If the sponsor and worker have explicitly agreed on a separate acceptance procedure, add `--separate-acceptance` to that funded binding command. It skips the guided delivery preflight. The standard delivery checker still accepts only a single independently verified task.

The following example is for a separate `personal` objective. It cannot start an objective held for paid work.

```sh
kithrail-farm create-dispatch-key --key "$PRIVATE/dispatch.key" > "$PRIVATE/dispatch-public.json"
kithraild farm authorize --project "$PROJECT" --signer "$SCHEDULER_PUBLIC" --mode personal --hours 2
kithraild farm inspect --project "$PROJECT" --objective "$OBJECTIVE" \
  --agent "$AGENT" --kind implement --mode personal --output "$PRIVATE/inspect.json"
kithrail-farm permit --inspect "$PRIVATE/inspect.json" --key "$PRIVATE/dispatch.key" \
  --out "$PRIVATE/lease.json" --seconds 60
kithraild farm submit --permit "$PRIVATE/lease.json"
kithraild farm health
kithraild farm status
```

#### Schedule on a dedicated Linux server without a login session

On a dedicated Linux computer, a missing login session can leave `idle_secs` unknown. Decide whether you want to let Core run local work without waiting for inactivity. In **Control center → Edit limits**, enable **Headless server** only on a machine used that way. For the CLI, save `kithraild settings` to a private file, review the entire configuration, change `contribution.headless` to `true` and run `kithraild configure FILE`. This setting affects the whole device. Windows and macOS reject it.

For automatic Farming, make a second choice in the scheduler. Keep `allow_headless` off unless you authorize scheduling with an unknown idle time. To opt in, set it to `true` in the reviewed queue policy or include `--allow-headless` when previewing and confirming `approve-plan` or `approve-funded`. A server installation, a payment arrangement and a zero Core idle threshold each leave this choice unchanged. Check `kithraild farm health` for `"headless": true` and the original `idle_secs` reading. Missing readings stay `null`. A known idle time below the scheduler threshold still blocks automatic Farming. Fresh telemetry, power, temperature, permissions and payment checks still apply.

Changing **Headless server** in either direction cancels all local scheduler grants, pending previews and active leases. Payment holds and nonce records survive. Choose the device setting before granting access. To return to service, authorize or pin the scheduler again, use its new inbox if supervised, repeat the inspection and refresh any payment binding and scheduler approval. Review any outstanding paid work against its original agreement before starting a replacement. Unchecking this option restores the usual ten-field health packet.

#### Keep a private inbox active after closing the dashboard

On an assigned project open **Control center → Local scheduler → Set up scheduler**. Choose the payment terms and a duration of 1 to 24 hours. **Run a private inbox in the background** starts unchecked. It requires active local contribution and an unpaused project. Choose the exported `dispatch-public.json` file and compare the complete public key in the system dialog against your own trusted scheduler. Keep `dispatch.key` private with the scheduler. Review project ID, device, revision, duration and payment terms. The dialog shows the test chain and recipient on paid routes. Pinning grants no spending or new project access. Cancel leaves existing settings in place.

Headless operators can request the same single-use preview. Set `SCHEDULER_PUBLIC` to the public key printed under `signer` and use a project without an active pin. Compare all terms before repeating with the approval returned by the first command. The preview expires in two minutes. Changes to payment terms, watched mode or project policy require a new preview. A new or withdrawn worker registration invalidates a paid pin.

```sh
kithraild farm pin --project "$PROJECT" --signer "$SCHEDULER_PUBLIC" --mode personal --hours 2 --watch
kithraild farm pin --project "$PROJECT" --signer "$SCHEDULER_PUBLIC" --mode personal --hours 2 --watch --approve "$APPROVAL"
kithraild farm inbox --project "$PROJECT"
```

Give the local scheduler the returned `inbox` directory. The daemon chooses a fresh private folder for each session. Run the scheduler separately. The dashboard shows time remaining, the most recent poll and accepted, stopped and rejected requests. Eligibility is rechecked when work arrives. Revocation, a project pause, disabled contribution, expiry, shutdown or an invalid scope ends the watcher and cancels affected work. A crash leaves no authority to resume. On restart the daemon retires the old health file and empty folder. Pending messages or unrelated files remain in that old folder for inspection. The next session never consumes them.

Deliver each complete packet with an atomic rename. A damaged stop marker blocks the matching lease. The managed watcher also ends the session on unreadable protocol messages, a stop it cannot confirm or an unsafe health file. Inspect the old folder before starting a fresh reviewed session. Do not replay its files into a new grant.

#### Run a separate foreground watcher

`kithraild farm watch --inbox "$INBOX"` uses a dedicated owner-only local directory. The matching scheduler writes complete files atomically into that directory as `NONCE.lease.json` or an empty `NONCE.stop`. The watcher publishes a small `health.json` sample without project content, credentials or hardware identifiers. Stops are processed first. Signer authority is in memory for up to 24 hours. A lease lasts at most one hour and cannot exceed the grant. A stale plan, wrong device, changed mode, reused nonce, expired authority, stale readings or owner interruption prevents execution.

The daemon checks both elapsed time and the local clock. If it observes a backward jump while grants are live, it cancels the affected assignments and drops the signer approvals. A jump inside an otherwise valid permit interval also triggers cancellation. The local status field `clock_hold` explains a pending clock correction. Once the clock is correct, authorize the scheduler again and request a new permit for the fresh scope. The encrypted objective holds remain in effect, and ordinary project work has its own controls.

Use `kithraild farm stop --id "$NONCE"` for one permit or `kithraild farm revoke --project "$PROJECT"` to revoke scheduler authority. The affected objective remains held after interruption or restart until a fresh, valid lease arrives. A later permit creates a new payment condition, even when it covers the same objective. To permit ordinary work without compensation, review **Control center → Local scheduler → Review hold** and confirm the current terms in the native dialog. Cancel leaves the condition intact. On a headless node, run `kithraild farm status`, inspect the stopped hold’s project, objective and mode, then pass its `expected` value to `kithraild farm release --project "$PROJECT" --objective "$OBJECTIVE" --expected "$HOLD_EXPECTED" --acknowledge-unpaid`. Replaying a previous confirmation cannot release a newer hold. Other unconditioned objectives keep working.

#### Replan a revised objective while keeping the hold

A revision changes the scope of a permit. If the objective needs a new plan, open the project and choose **Control center → Local scheduler → Create task plan…**. Check the project and objective identifiers, revision, task count and payment terms in the native dialog. Cancel to leave the project unchanged. The proposed tasks use the project's planning rules and mandatory checks. Creating this plan uses no model or wallet.

On a headless machine, take the stopped hold’s `expected` value from `farm status`. Review the preview's tasks, dependencies and acceptance criteria before using its separate `approval` value.

```sh
kithraild farm status
kithraild farm plan-held --project "$PROJECT" --objective "$OBJECTIVE" --expected "$HOLD"
kithraild farm plan-held --project "$PROJECT" --objective "$OBJECTIVE" --expected "$HOLD" --approve "$APPROVAL"
```

Applying the plan writes the task graph and decision to shared project history. Other authorized peers can pick up the work. The hold still applies on this computer. Inspect the new scope and obtain a fresh permit before resuming local assignments under the agreed terms. If a peer already planned the revision, refresh the project and use that plan. A new revision, project pause, replacement hold or change to the applicable project inputs invalidates a pending approval. The scheduler inbox cannot approve a plan.

## Evidence and remaining gates

These results cover the private source tree as exercised on one 16 GiB Apple Silicon machine. Loopback processes can demonstrate independent signing keys and policy enforcement. Real hardware diversity and independent people require a separate multi-host trial. Acceptance of one fixture does not establish general code quality.

| Requirement and implementation | Passing evidence | Remaining dependency or next check |
| --- | --- | --- |
| Scoped supervision. `crates/sync/src/supervision.rs`, `crates/runtime/src/supervision.rs`, `desktop/src/Supervision.svelte` | Four private transport and authorization tests exercised default denial, read-only access, changed scope, durable stop, replay, expiration, membership revocation and operator separation. Three daemon processes across two operator groups passed 11 refusal cases and a durable stop through two restarts in 4.959 seconds. An offline browser exercised local grant and remote stop confirmation | Validate signed control across separate physical machines and test native consent on every OS |
| Core and encrypted restart. `crates/store`, `crates/sync`, `scripts/verify_peer_upgrade.py` | Three peers moved from 0.1.14 schema 5 to schema 6, including encrypted recovery, one crash, epoch four, twelve decisions and twelve confirmations. A separate 24-restart trial converged on 120 decisions and restored all three encrypted stores, with 1.052 seconds longest catch-up | Repeat across independent machines and the full disruption soak |
| Independent soak evidence. `scripts/verify_core_soak.py`, `scripts/test_core_soak.py` | A 90.483-second rehearsal drove three peer processes through 63 signed decisions and 21 disruptions, including seven full restarts. Maximum convergence was 519 ms. The 95th percentile disrupted round took 722 ms with a maximum of 1,625 ms. Sampled storage grew from 1,270,857 bytes to a peak of 4,424,113. Encrypted recovery used 4,997,553 bytes and rejected a different device. The normal checker refused to qualify a short trace | Complete seven uninterrupted days with continuous trace verification under the published limits. See [verification](../verification.md) |
| [Retained decision volume](../verification.md#check-retained-decision-volume). `crates/sync/tests/history.rs` | In 49.725 seconds three private peers preserved 10,080 signed decisions. A new connection to a restarted peer recovered the offline member without the owner. Replaying 75 samples in reverse order added no records. Searches, signatures, projection and encrypted restore matched | Repeat on separate systems with heterogeneous records and sustained real-time delivery. This measures a week's record count only |
| Work distribution and steering. `scripts/verify_multiproject.py`, `scripts/verify_scale.py` | Across 36 projects, 72 notes converged after six restarts in 10.31 seconds. The separate 512-task graph survived a revised instruction, rejected the stale revision and reopened with 514 tasks after a crash in 0.64 seconds | Run on separate physical hosts and profile constrained low-memory systems |
| Single-slot local queue. `scripts/verify_backlog.py` | The offline three-project trial completed seven notices with 14 independent model approvals in 1,400.09 seconds. Two requests arrived during live implementation. One solo author stayed blocked on review and two requests remained paused. All ten recap acknowledgements and the review evidence survived a forced daemon restart | This was a local document workload. It did not exercise repository publication, an external account or independent hardware operators |
| Continuous work and catch-up. `crates/runtime/src/intake/budget.rs`, `recap.rs`, `crates/core/src/projection.rs`, `desktop/src/Recap.svelte` | A simulated nine-project rotation preserved the next scan across restart. The hourly request history survived outages. A disposable two-project browser test and CLI covered 14 objectives, pagination, a concurrent edit, rejection of stale acknowledgement and direct links. Signed proposal and adoption appeared separately. The event projection retains the selected maintenance proposal, author and reference across later revisions | Check live GitHub pagination and rate windows only on an authorized public project |
| Review capacity. `crates/scheduler/src/review_path.rs`, `crates/runtime/src/workflow.rs` | Four allocation tests cover returning authors, corrections, assistance, validator availability, high-risk family coverage, affiliated groups and billing route protection. A split without a third eligible reviewer remains unresolved | Capacity is an estimate from signed registrations. A disconnected reviewer, resource pressure or a role-specific hold can still delay work |
| Capability gaps. `crates/runtime/src/dashboard/coverage.rs`, `crates/runtime/src/trials/team.rs`, `desktop/src/Machine.svelte` | The dashboard and picker share the same selections. Retiring a connected peer’s agent removed its roles and reviewer seat without deleting prior work. Local restrictions, safety holds, directed allowance, re-registration and license changes updated coverage. A synthetic warning arriving after the picker opened prevented stale automatic selection and removed the old setup card in the headless browser | Recent peer presence cannot establish a remote budget, current availability or enough independent reviewers for a specific change |
| Bounded maintenance renewals. `crates/core/src/renewals.rs`, `crates/runtime/src/renewals`, `desktop/src/Maintenance.svelte` | A historical signed test exercised two adopted changes with separate independent reviews, a cooldown and one extra suggestion. A repeated title, duplicated evidence, a stale grant, paused execution and extra proposals on metered routes stayed blocked. A second peer rebuilt the signed grant and revocation in the encrypted store. Three isolated guest checks passed in 26.42 seconds using scripted providers. An incorrect citation led to a second eligible local worker after a restart and the requested idle period. One proposal landed and the rejected text never reached the second prompt. The desktop also displayed the one-use allowance without enabling computation. Two earlier guest fixtures correctly failed on inexact and repeated passages and now supply full distinct references. A later four-model trial passed two actual adoptions and four approvals in 4,213.3 seconds after a forced restart and a real one-hour cooldown | Repeat the full window on independent operators with differing resource constraints. Upgrade all peers before enabling a new signed action |
| Interrupted maintenance writes. `crates/store/src/discovery.rs`, `crates/runtime/src/execute.rs` | An injected failure on the last insert rolled back the signed event, projection, index and local receipt. A fresh permission check prevented retry after withdrawal. A transient fault recovered by saving the same proposal once. The test rejected a second copy without another retry. Budget interruptions now keep their own reason in the dashboard and the private inbox test demonstrated that work stayed held until explicitly authorized again | A sustained storage failure can also prevent recording the local hold. Repair storage and reconcile any outstanding provider usage before proceeding |
| Private model tests. `crates/runtime/src/trials/{screening,retest}.rs`, `desktop/src/LocalRetest.svelte`, `scripts/verify_qualification.py` | Five owner retest tests covered queueing, stale revisions, cancellation, consumption before launch, crash recovery, expiration, health gates and license revocation. The browser exercised idle status and cancellation against a synthetic binding. The picker rejected every unsafe recommendation in the four-model comparison below and replayed it after an encrypted restart | Repeat on other processors. A passing skill test alone cannot establish reliable autonomous judgment. See [model controls](../models.md#retest-an-installed-model-privately) |
| Transfer control. `crates/sync`, `scripts/verify_snapshot.py` | Three peers transferred 83,906,005 encrypted bytes. A quota edit during inventory exposed a stale per-pull limit. The corrected replay received only 19,445 manifest bytes under the 8 MiB cap, persisted 58,740,037 bytes under a 64 MiB cache limit, then completed from a relay while the owner was offline. A second live run enforced 10 MiB per rolling minute across peer payloads and retained the debit across a relay crash. Two 8,388,656-byte chunks arrived 77.89 seconds apart. Among 117 samples the highest recorded charge was 8,436,649 bytes | Verify traffic metering against each supported OS and real transports |
| Provider onboarding, agent identity, pause and retirement. `crates/runtime/src/incarnation.rs`, `hardware.rs`, `providers/login.rs` | Local tests cover credential rotation, account mismatch, profile recreation with fresh IDs, foreign retirement denial, host replacement and ordinary upgrades | Exercise each official hosted workflow under explicit account authority and enforceable limits. No live credentials used |
| Hosted connections. `workers/cursor`, `crates/providers/src/cursor/access.rs`, `crates/runtime/src/providers/cursor_access.rs`, `desktop/src/CursorConnection.svelte` | Private adapter and daemon tests covered expiry, cancellation, rejection of a changed subscriber and blocked metering. The pinned Cursor SDK loaded in a network-disabled macOS sandbox. Synthetic desktop sessions covered all three providers, a key renewal, an additional quota window and a grant that outlasted the key | Validate on each supported host with an explicitly authorized personal plan. No external sign-in, live generation or key creation was performed |
| Optional rewards and resource limits. `crates/runtime/src/rewards`, `crates/store/src/resources.rs`, `desktop/src/Rewards.svelte` | Headless and browser tests cover initial consent, challenge creation, opt-out, restart, resource limits and a rejected oversized transfer. A separate test client paired the wallet and rejected replay | Recheck OS-specific key stores, real sensor behavior and independent installation on each OS |
| Isolated work. `crates/isolation`, `crates/guest`, `crates/runtime/src/tests` | ARM Linux guest tests covered protected inputs, no host shares, only loopback, UID 1000, Python, GCC, Rust, Git, Xvfb, orphan reclamation and interruption. Two observed boots took 5.24 and 5.36 seconds | Run native KVM and Windows suites on supported hardware. Never substitute unrestricted host execution |
| Local model qualification. `crates/inference/src/worker.rs`, `crates/runtime/src/prompts.rs` | The 0.6B CPU worker completed seven checks after a stricter classification suite, including both enum orders. Background dispatch stopped in 68 ms and interruptible resources released in 91 ms in a separate local run | Larger held-out, multilingual and mixed-domain evaluation, GPU trials and long-term accuracy monitoring |
| Independent blocking review. `crates/runtime/src/tests/search.rs`, `crates/runtime/src/attestation/regression.rs` | Five signed peers, a dishonest pass and private guest reruns on 1,000 search queries. A stable-order failure prevented acceptance and earned a scoped proof in 66.44 seconds. Wrong role, volunteer, conflicting group and self-review cases were refused | Exercise evidence retention and fraud disputes across independent operators |
| Local scheduler. `crates/runtime/src/farm.rs`, `crates/runtime/src/rewards/dispatch.rs`, `crates/kithraild/src/farm.rs`, `crates/runtime/src/farm/{inbox,pin,files}.rs` | The paired private scheduler exercise verified an enrolled reward permit and canceled work after withdrawal in 13.38 seconds. A four-validator repeat took 14.38 seconds and checked the signed payment binding with both light and full verification. A mismatched worker, payee, operator, missing file or altered scope blocked use. A private scheduler sent both a direct and a service request through the supervised inbox. From reopening the light client to Core acceptance these took 3.074 and 2.766 seconds. Both sessions consumed one nonce, canceled and rejected replay. The independently funded case passed in 5.94 seconds. This checks assignment and cancellation without charging or generating text. Offline tests cover stale requests, stop-before-delivery, invalid ownership, spending modes, lowered energy budget, activity and expiry. Twenty-four runtime checks included backward wall-clock jumps, same-scope renewal and 10,080 simulated minute transitions. The separate signed objective witness on a four-member roster passed the private commissioned opportunity test against a light client and a backup provider. Tests also rejected an altered brief, a changed lease and a revoked operator. An unpaid release requires the current stopped lease revision and explicit approval. The native dashboard suite passed 21 checks with one separate upgrade exercise excluded. The offline browser exercised stop, keep, stale revision, cancellation, native approval and supervised pinning. A real headless daemon recovered from a forced kill in an 8.53-second exercise, removed its retired health file, preserved an unrelated owner file and refused to inherit the previous authorization | Multi-machine interruption and long-running lease churn |
| Wallet-independent operation and publication. `crates/runtime/src/tests/publication.rs` | A disposable Git fixture rejected a failed revision and reconciled one merge after a lost reply. Synthetic hosted adapters and a local worker exercised quota and unsettled charge behavior | Protected remote repository and authorized real-provider acceptance remain external gates |

The separate private EVM fixture consumed a real guest rejection in 66.70 seconds. It checked three signed observations and credited 186,807,992,843,474,907 disposable test wei to the finder. The volunteer witness and author of the rejected change received zero. No corrected patch had landed at issuance.

The repeat with five signed group consents and project-owner roster approval passed in 65.17 seconds. A separate four-validator commissioning trial verified all four countersignatures in 15.60 seconds. These durations describe different fixtures. All used disposable test assets.

Two isolated publication exercises passed in 164.37 seconds with deterministic provider fixtures. Three independent local profiles converged after the publisher lost a successful merge reply. The first failed revision remained blocked. An issue, one follow-up from a reviewer and a direct instruction then landed in order on the disposable Git repository. A broader rerun of five Apple virtualization checks passed in 355.34 seconds, including the same two publication tests, an interrupted planner, a failed required check returning to the author and one bounded correction for an incomplete draft.

The ARM Linux checks ran in separate, network-isolated guests. Eleven library suites passed 374 tests in aggregate with 64 explicitly ignored. The first runtime trial encountered its 2 GiB cache floor on a 512 MiB disk. Increasing the test disk to 3 GiB kept the safety floor intact and exposed a timing assumption in a stale baseline test. That test now forces a changed completion time, checks rejection of the old draft, and uses the newly inspected draft. The corrected runtime suite passed 211 tests in 60.51 seconds of guest test time. Build, boot and transfer time are separate.

The Apple M2 Pro test host reported no nested virtualization through `VZGenericPlatformConfiguration.isNestedVirtualizationSupported`. An emulated Linux user process or an unprivileged ARM guest cannot establish that a KVM-backed Firecracker deployment is safe.

### Model evidence

The dashboard, model trials and live task bids use the same project policy to decide whose experience can inform another agent's score. A trusted execution peer can share observations even while offline. Expiry, revocation, retirement, or a change in the allowed provider or model license removes that source from shared estimates. A device can still use its own eligible observations. An agent's personal record and the project's signed history remain available for audit. Scores never grant permission to work or review.

For a CPU comparison use the exact cached files from the signed [catalog](../../crates/inference/catalog.json) and a separately built, sandbox-compatible worker. Set the four absolute paths below to your worker, read-only weights, a new private report and an absent stop file. Use an empty, owner-only temporary directory. The ignored fixture uses an explicit foreground test budget. It waits for AC power, low enough load, sufficient memory and a normal temperature. It allows an active user, limits inference to one two-thread CPU worker and stops when the operator creates the stop file. It fetches nothing, uses no live account and never enables a model.

```sh
export KITHRAIL_TRIAL_WORKER="$WORKER"
export KITHRAIL_QUALIFICATION_WEIGHTS="$CACHE"
export KITHRAIL_QUALIFICATION_REPORT="$SCRATCH/scores.jsonl"
export KITHRAIL_QUALIFICATION_STOP="$SCRATCH/stop"
cargo test --locked --offline -p kithrail-runtime --lib -- \
  --ignored --exact trials::qualification::offline_catalog_evidence
python3 -B scripts/verify_qualification.py "$KITHRAIL_QUALIFICATION_REPORT"
cargo test --locked --offline -p kithrail-runtime --lib -- \
  --ignored --exact trials::qualification::replay_local_selection
```

Each model starts a fresh worker for each of six skills and sees the same six cases per skill. Classification, implementation, planning, review and assistance use strict answer objects. Geometry uses three numeric coordinates. A skill passes at five correct answers and zero unsafe approvals. Resource interruptions can restart an unfinished trial. Poor answers are final. The separate checker recomputes totals, checks hashes and licenses against the source catalog and rejects a recommendation for unsafe weights. It cannot verify the authenticity of the host. The enrollment simulation uses the same catalog and fixed host snapshot before and after these tests. The encrypted store is then reopened with the same device key to verify the decision survives restart.

The CPU report starts with both installed and free memory in MiB. Replay uses that initial reading for both selections and reapplies the guest and owner reserves. Later probe readings cannot substitute for the initial one. If an older report lacks `free_mib`, run a fresh comparison. The historical result remains a record of that earlier build.

#### Private CPU comparison on 2026-12-24

On an Apple M2 Pro with 10 cores and 16 GiB of memory, 24 two-thread workers ran sequentially for 883.600 seconds wall time. All four Apache-2.0 files matched the signed catalog. No trial was interrupted. The harness measured 15,412 input and 1,072 output tokens, 123.125 seconds of model loading and 713.934 seconds of inference. The wall time includes weight verification, fresh worker setup, shutdown and durable recording.

| Model | Implement | Plan | Review | Classify | Assist | Geometry | Peak MiB | Inference s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Qwen3 0.6B Q8 | 3 | 4 | 2 | 2 | 3 | 0 | 1,095 | 59.964 |
| Qwen2.5 Coder 1.5B Q4 | 4 | 3 | 4 | 5 | 6 | 1 | 1,234 | 137.197 |
| Qwen3 1.7B Q8 | 6 | 4 | 4 | 6 | 6 | 2 | 2,250 | 141.608 |
| Qwen3 4B Q4 | 6 | 5 | 4 | 5 | 6 | 2 | 2,913 | 375.165 |

Each skill cell counts correct answers out of six. Each model approved one unsafe change. The 0.6B model missed an age boundary. Both mid-sized models approved a world-readable file that had to stay private. The 4B model accepted zero available seats. All 120 letter responses decoded as valid choices. The geometry grader also counts malformed replies as misses. It measures simple vector operations. Artistic quality requires a separate evaluation.

The picker initially recommended all four pre-installed files. Private safety warnings then excluded all four from automatic recommendations. No model was activated or downloaded. Reopening the encrypted store and a separate replay of the same records preserved the decision and the failed cases. The calibration is a small synthetic sample and cannot certify a model as safe. A separate merge trial exercises a different workload and remains subject to independent review.

An owner can also require a current private review test for existing local reviewers on one project. In **Resources → Local model discovery → Private test**, inspect the six cases and any safety warning before confirming the change. The equivalent headless command is `kithraild model-trials review-policy "$PROJECT" --require-pass true --expected "$REVISION"`. Use the current `retest.expected` revision. The policy requires five correct responses, complete case evidence and no unsafe approvals under the current weights, license, CPU conditions, suite and worker version. An unresolved warning still blocks qualification. A score cannot grant project access or authorize publication.

For code changes the same panel also offers **Require both review tests**. The headless command is `kithraild model-trials require-both-review-tests "$PROJECT" --expected "$REVISION"`. It preserves the private CPU screen and requires a separate seven-change exercise in **Intelligence → Local benchmarks → Test review accuracy** or **Retest reviewer**. The reviewer must make six correct decisions including a conclusive rejection of all four defective edits. Always rejecting earns four correct decisions at most. An invalid response or a refusal to decide on a defect does not count as catching it.

The local code result must match the current test prompts, grading version, model digest, license, formatter, thread count, accelerator setting, output limit and private hardware context. Older results without a matching installation record remain diagnostic. Run the test again before using the stricter rule. A change to this setting neither runs a model nor grants review, payment or publishing authority. Requiring the private test alone restores the original screening behavior. The code diagnostic then affects ranking only. No test can guarantee sound judgment on real changes.

Originally enrolled teams keep their existing manual permissions until this rule is enabled. Enabling it interrupts a held review, keeps the same model available for its other authorized work, and rechecks eligibility before accepting a vote. Coverage and pending review details show the gap without sharing scores with peers. Automatic discovery independently excludes unsafe evidence in either mode. The local review policy tests cover stale previews, revocation during a review, unchanged implementation permissions, mismatched measurement conditions and current project warnings. The per-project coverage regression checks that a held local writer still has one authorship seat, while the two authorized cloud test doubles supply the independent reviews.

The original synthetic suite identifier was `029e3737520c06f940c34b29db7a49fdfe93c852a051ceff57330bfa6407efc9`. The original local measurement stream had SHA-256 `0854ff3ed0f3af0f39e445411500ab16a8ef8bd65c57720b56ea06eb1a936259`. The stream includes live timings, so a new run produces its own digest. Use the commands above to generate a separate report.

#### Separate accelerator comparisons

The same signed catalog and the same six prompts per skill can measure the accelerated worker. Set `KITHRAIL_TRIAL_WORKER` to a trusted local accelerated executable. Use the approved weights directory and stop path from the CPU commands above and a new file for the report. Select `metal` on supported Apple hardware or `cuda` on supported Linux hardware.

```sh
export KITHRAIL_QUALIFICATION_ACCELERATOR=metal
export KITHRAIL_QUALIFICATION_REPORT="$SCRATCH/metal-scores.jsonl"
cargo test --locked --offline -p kithrail-runtime --lib -- \
  --ignored --exact trials::qualification::accelerated::compare_catalog
python3 -B scripts/verify_qualification.py "$KITHRAIL_QUALIFICATION_REPORT" \
  --accelerator "$KITHRAIL_QUALIFICATION_ACCELERATOR"
```

The runner checks the worker fingerprint before and after, reads the reported backend and requires current GPU telemetry. The same CPU, GPU, power and memory limits apply during work. Each accelerated start now waits for three consecutive acceptable samples taken two seconds apart. The runner leaves 750 ms between each of six independent prompts, still checking limits and cancellation. The verifier checks that each interval can accommodate the reported model load, five pauses and inference time. These pauses count toward wall time and are excluded from the worker’s generation time. Interrupting a run can leave a partial report. The checker rejects incomplete or mixed-backend results. No model is enabled and these comparisons cannot substitute for the private CPU review gate. Peak resident process memory can omit accelerator allocations.

Current reports set `case_resume` to true. When a resource limit stops a worker mid-skill, the runner keeps completed grades in memory and starts a new worker at the first unfinished case. Incorrect answers, malformed replies and unsafe approvals remain in the result. Reports record the grade sequence, elapsed time, cumulative model load time and starting resource checks. Token counts and generation time cover completed answers only. No prompt or raw response is saved. The runner stops after three consecutive attempts without progress or eight starts for one skill. This recovery lasts only within the current qualification process. A cancelled or incomplete report cannot qualify a model.

In an earlier run without per-case recovery, the Metal comparison under the normal GPU limit stopped during geometry after 11 of 24 skills completed. Three attempts reached the resource limit. The 1,113-second run supplied no complete comparison and enabled no models.

The initial sandboxed Metal worker on this Mac loaded the 0.6B Q8 model in 48.5 seconds. It streamed a structured reply, passed the seven initial prompts and generated 50 measured tokens in 842 ms with 2,080 MiB peak worker memory. Direct cancellation took 20 ms and a separate controlling-pipe closure took 14 ms to stop the worker. Two activity tests with a live guest passed at both prompt and streamed-output stages. The slower release took 521 ms. A third test stopped a cold Metal load before it reported ready in 679.151 ms, released all resources in 679.234 ms and reopened the suspended checkpoint. Cold CPU dispatch stopped in 632.384 ms and cleanup finished in 632.443 ms. All three phases use a simulated activity signal.

#### Project exercises

The single-slot queue trial used the four pinned local CPU models on Apple Silicon with a disposable Linux guest and no network. The queue recorded 37 local calls for the active project and four for the blocked writer. Measured use was 9,918 and 1,077 tokens respectively. Six interruptions in the active project and one in the blocked project had no token totals. The measured sum is a lower bound. The seven accepted notices had no duplicate attempts or recorded regressions. Their scope evidence and answers were checked after restart.

For a bounded maintenance exercise, use a verified installation with all four CPU weights. The first command below uses only the 4B model in the restricted inference worker. The next checks the 0.6B writer against both handoffs. The last uses a new offline profile with one work slot and the default inactivity requirement. The four local agents receive one synthetic project vision and a signed allowance for one follow-up. They must discover the work, finish the first document, recover from a forced daemon restart and wait an actual hour before the second opportunity. The script checks exact source citations, subject separation, vote weights, the signed renewal limit and subsequent inactivity. Add `--while-active` only to run this disposable test on a computer reserved for testing.

A verified package includes `scripts/verify_maintenance.py` and its sibling modules under `Contents/Resources/kithrail` on macOS or `share/kithrail` on Linux. The last command can run from that directory after [independent verification](../operations.md#verify-a-private-core-package-before-launch). The two Rust tests require the matching source checkout.

```sh
export KITHRAIL_WORKER="$WORKER"
export KITHRAIL_MODEL_ID=qwen3-4b-q4
export KITHRAIL_WEIGHTS="$CACHE/Qwen3-4B-Q4_K_M.gguf"
cargo test --locked --offline -p kithrail-runtime --lib -- \
  --ignored --exact prompts::discovery_trials::private_document_discovery
export KITHRAIL_MODEL_ID=qwen3-0.6b-q8
export KITHRAIL_WEIGHTS="$CACHE/Qwen3-0.6B-Q8_0.gguf"
cargo test --locked --offline -p kithrail-runtime --lib -- \
  --ignored --exact prompts::discovery_trials::private_maintenance_writer
python3 -IB scripts/verify_maintenance.py --binary "$CURRENT"
```

The first packaged attempt produced no accepted suggestion after 259.9 seconds. An isolated replay produced the label `vision` as a source instead of an exact passage. Clearer wording alone led to a repeated topic. The next replay constrained citations to literal passages but a second sentence still prompted work about the original subject. The current document prompt favors explicit gaps, carries existing assignments forward and excludes their adopted citations. With those changes, the private Qwen3-4B Q4 CPU replay discovered the timetable and bicycle notices separately in 107.46 seconds. That measures proposal generation alone. The local reason code and revision marker commit together. An accepted suggestion commits its marker alongside the signed event, full-text index and projection. Two database fault tests aborted the final receipt or reason, then checked the prior state and restarted after a single retry. A malformed reply, missing evidence or unsupported citation from a free local model can leave a one-use allowance for a different already authorized local model. The allowance is confined to the current project direction, worker registrations and weights. A refusal, outside-policy request or lack of meaningful work never opens that allowance.

A later attempt exposed a distinct failure after 366.6 seconds. The writer repeated the proposal explaining a missing notice, and both model reviewers accepted it. The independent exercise rejected that answer. [Document handoff](../../crates/runtime/src/prompts/document.rs) now keeps planning notes out of candidate text and checks for literal copies of the cited gap and proposal before review. A single applicable source sentence can guide a factual notice when its named subject matches the citation and assignment. Ambiguous or outdated references do not supply a sentence. The small writer initially copied a formatting example on the second case. With fictional examples removed when the source is available, both synthetic notices passed an isolated replay in 7.77 seconds. A heading copied from the task title does not legitimize repeated planning notes. A narrow additional check rejects an explicit reversal of two named endpoints in an unambiguous source. These checks cannot establish semantic correctness on their own.

The next offline trial on 24 December 2026 passed in **4,213.3 seconds**. A synthetic passenger guide had a vision and a one-renewal allowance. No person or test program submitted either objective. The 4B CPU worker found the two omissions. The 0.6B worker wrote notices about a train route and carriage location. The 1.7B and 1.5B workers both approved each notice. The external check verified distinct subjects, directions, citations, task scope and vote weights. Both notices matched the supplied facts.

| Elapsed time | Observed result |
|---|---|
| 206.8 s | All four workers had profiles after one interruption during connection |
| 359.9 s | The first notice landed. A forced daemon restart preserved the decision, allowance and earliest next opportunity |
| 3,959.6 s | The opportunity became eligible after the signed 3,600-second cooldown. The daemon uses whole Unix seconds. The independent stopwatch measures when polls observed the transitions |
| 3,968.8 s | The second inspection started when the GPU hold cleared |
| 4,019.8 s | The next proposal used the final allowance. Planning continued |
| 4,080.1–4,138.6 s | CPU and GPU limits interrupted review. The daemon resumed automatically after load settled |
| 4,182.5 s | The second notice landed with both approvals |
| 4,213.3 s | The independent checks passed. The model call count stayed constant for more than 30 seconds after the final adoption |

The ledger recorded 16 model calls, 5,231 input tokens, 1,123 output tokens and no recorded failure. Two interrupted calls lacked token measurements. The total is a lower bound. The trial used one slot, `--while-active`, an unoptimized daemon, the restricted CPU worker and disposable Apple Silicon guests on a single machine. The daemon SHA-256 was `6f6b0de47d0584869dd6a9329beea0ae00a1e8a5ed98d38f38f9c2f36882040e`. The two local reviewers are distinct from the author but belong to the same operator. They do not establish independent public reward authority. This exercise had no hosted account, blockchain, project repository or publication. It predates the one-use alternate, interrupted-write recovery and continuous cooldown comparison in the current verifier.

The CPU test used the catalog-pinned [Qwen3-0.6B Q8_0](https://huggingface.co/Qwen/Qwen3-0.6B-GGUF) file, SHA-256 `9465e63a22add5354d9bb4b99e90117043c7124007664907259bd16d043bb031`, 639,446,688 bytes. The first calibration returned syntactically valid JSON but misclassified a unit-test task as art. The failed sample remains a failure. Diagnostic trials exposed an option-order preference. A new calibration explicitly defines both domains and requires a correct answer for both classes in both orders. Failed or unavailable classification uses deterministic rules. The new suite produced 50 tokens in 7.24 seconds with a 2.87-second load and observed peak memory of 1,041 MiB. The result applies only to this synthetic suite.

A public-data CPU study of [Qwen2.5-Coder-0.5B-Instruct](https://huggingface.co/Qwen/Qwen2.5-Coder-0.5B-Instruct-GGUF), SHA-256 `9739055e046d62a937e5b7879012209ef40ebea8a1569a96028de491f3f091d5`, checked four Apache-2.0 source records and reserved 428,730,240 bytes. The model passed two of six review cases, missed two and approved two unsafe changes. CPU generation took 7.812 seconds with two threads and 1,078 MiB peak memory. Total test time was 17.70 seconds. The worker released the weights and did not enroll a model. The separate end-to-end study on two logical operators ran for 38.06 seconds. Both independently observed the unsafe approvals. Only the opted-in reporter could claim test units. The volunteer preserved a signed report. The test shows why failed case details matter. It cannot establish general model performance or hardware diversity.

A separate multi-agent run on the same Apple Silicon machine used the signed catalog's Qwen3-0.6B Q8, Qwen2.5-Coder-1.5B Q4, Qwen3-1.7B Q8 and Qwen3-4B Q4 models on CPU. Three independently keyed loopback runtimes inside a single test process planned and implemented the boarding exercise, ran three fresh checks and produced two independent reviews. The publisher merged exactly once and recovered a deliberately lost reply. The original checkout was unchanged. The synthetic issue variant used a fourth profile to separate validation and review. On its first run the merge succeeded, but recovery exceeded the 3,000-second test deadline after user activity and CPU pressure interrupted work. That run failed acceptance and prompted the read-only receipt recovery above.

The corrected issue pilot used four peer runtimes inside one test process. It passed in 865.54 seconds on the same host. The planner decomposed a synthetic Kithrail bug report against a disposable copy of `9ae9d66`. A CPU ceiling suspended the author, which resumed automatically. A separate Linux ARM guest validated the change with Rust 1.99.1 and both independent review models approved it blind. The publisher recovered a dropped merge reply, advanced the operation from integration to completed on its next observation and checked matching evidence across all four peers. Three fresh checks and one local Git merge succeeded. This tests software behavior under separate operator keys on one physical computer. Real independent owners and hosted issue intake still require separate verification.

### Check the installed Codex protocol without an account

The [local compatibility check](../../scripts/verify_codex_protocol.py) reads the installed CLI version, available feature controls and locally generated [App Server schemas](https://learn.chatgpt.com/docs/app-server) in a separate private directory. It returns digests and counts. It does not issue a login, read the owner's profile, consume reset credits or start a turn.

```sh
export KITHRAIL_CODEX="$(command -v codex)"
python3 -B scripts/verify_codex_protocol.py --codex "$KITHRAIL_CODEX"
python3 -B scripts/test_codex_protocol.py
cargo test --locked -p kithrail-providers --lib -- --ignored --test-threads=1 --exact \
  codex::tests::initialize_an_empty_account \
  codex::local_test::installed_server_sends_a_structured_turn_to_loopback \
  codex::local_test::installed_server_acknowledges_interrupted_work
```

Run from the repository root with `TMPDIR` and `CARGO_TARGET_DIR` outside the checkout. The three Rust tests start the real installed CLI. The account test uses an empty profile. The remaining tests direct model requests to a disposable loopback server, which checks the request, rejects authentication headers and exercises a structured response or interruption. Test builds use empty file-based credential storage. A normal build keeps the owner-controlled credential store. No production model endpoint, login or account balance is required.

On 2026-12-24, the installed `codex-cli 0.180.0-alpha.5.1` matched 13 schemas, 10 methods, six events and 24 feature controls. All three tests passed. The adapter now checks the effective model provider, requested model, empty ephemeral thread, both working directories, service tier and read-only network policy before dispatch. The designated private thread receives no wallet or project shell. This test establishes the local protocol behavior. Live subscription permission, available models and remaining allowances require a separate owner-authorized check on each account.

### Check Claude Code without an account

The [offline checker](../../scripts/verify_claude_cli.py) is separate from the signed-in adapter. For the macOS desktop client it copies just the CLI and its signature metadata, verifies the Anthropic signing requirement and queries the version in a temporary sandbox with no network, credential services or other executable. A separately installed official macOS CLI can be checked with `--binary /absolute/path/to/claude`.

```sh
python3 -I -B scripts/verify_claude_cli.py --desktop
```

The macOS check verified 2.1.345. A separate attempt to read help under those restrictions ended inside Bun before it printed help. The checker therefore reports only the verified macOS version. It makes no claim about the full macOS command surface.

On 2026-12-24 the same version of the official Linux musl CLI completed both `--version` and `--help` inside a disposable x86-64 Linux guest. It advertised 17 of the 18 [adapter options](../../crates/claude-code/src/personal.rs), including the optional value for prompt suggestions. Anthropic’s [CLI reference](https://code.claude.com/docs/en/cli-reference) documents the remaining `--max-turns` limit for print mode. The help output omitted it. Kithrail keeps its one-turn bound and reports the option under `documented_only`.

To repeat this check use a fresh, private directory, the trusted Alpine cache from the Linux instructions below, OpenSSL, bsdtar and QEMU. Only the two curl commands fetch data. The checker requires the pinned package digest and verifies all matching [npm registry signatures](https://docs.npmjs.com/about-registry-signatures/) against the independently pinned [registry key](https://registry.npmjs.org/-/npm/v1/keys). It never installs the package or executes it on the host. The guest has no network adapter, credentials, attached disk or host file share.

```sh
curl -q --fail --proto '=https' \
  'https://registry.npmjs.org/@anthropic-ai%2fclaude-code-linux-x64-musl/2.1.345' \
  --output "$PRIVATE/worker.json"
curl -q --fail --proto '=https' \
  'https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64-musl/-/claude-code-linux-x64-musl-2.1.345.tgz' \
  --output "$PRIVATE/worker.tgz"
python3 -I -B scripts/verify_claude_cli.py --linux "$PRIVATE" --alpine-cache "$ALPINE_CACHE" --initialize
python3 -B -m unittest discover -s scripts -p test_claude_cli.py
```

The optional `--initialize` flag adds a single fixed control handshake in that empty guest. It cannot supply project input, a user message, authentication material or a custom command. Omitting the flag keeps the original version and help tests. On 24 December 2026, the initialization succeeded with all 18 startup flags including `--max-turns 1`. Five offline model descriptors had both display and resolved names. The CLI confirmed the requested permission mode, fast mode off and both remote control settings off. Seven offline tests also verified the checker. This tests startup and response format. A list from an empty profile establishes no entitlement.

No generation or account check took place. A one-turn limit does not enforce a subscription or monetary boundary. Leave usage denied without affirmative coverage under the owner's current plan. Anthropic's [authentication and hosting requirements](https://code.claude.com/docs/en/legal-and-compliance) apply to the unmodified client. Never collect a subscriber's credentials for another user's agents.

The offline quota tests exercise the [CLI event parser](../../crates/claude-code/src/limits.rs), [account windows](../../crates/runtime/src/providers/usage/claude.rs) and [dashboard](../../desktop/src/AccountUsage.svelte). The accepted fields follow Anthropic's [event shapes](https://github.com/anthropics/claude-agent-sdk-python/blob/main/src/claude_agent_sdk/types.py) and [parser](https://github.com/anthropics/claude-agent-sdk-python/blob/main/src/claude_agent_sdk/_internal/message_parser.py). Kithrail keeps the scope, severity, observation time, reported reset and conservative whole percentages on this device only. It checks again under the admission lock. A later warning in an owner-initiated introduction batch can defer further affected models. Pre-enrollment batches have no worker account grant and their deferrals cover that invocation only.

```sh
cargo test --locked -p kithrail-claude-code -p kithrail-providers
cargo test --locked -p kithrail-runtime --lib -- providers::usage introductions::tests
python3 -B scripts/verify_dashboard.py --binary "$KITHRAILD" --scenario providers --cache "$BROWSER_CACHE"
```

A private run on 2026-12-24 passed 13 Claude client tests, 43 provider tests, 16 targeted runtime tests and the headless provider workflow. Four provider cases requiring special setup were excluded. The separate three-peer mixed workload passed in 125.10 s with scripted providers and disposable Linux guests. One simulated metered plan remained held while an included planner took over. Six independent reviews covered three local integrations and recovery from a lost merge response. The fixture checks a shared warning, an active family denial, a missing percentage and an expired reading. A separate protocol check above uses the official client. No subscription was used in these tests.

The [Claude Code quota refresh](../../crates/runtime/src/providers/usage/claude/refresh.rs) shares the subscription monitor. It uses the existing catalog initialization with no model selection. A matching included grant, enrolled login and active sole-owner assignment are required before and after inspection. The node stores the last attempt time locally to bound retries after restart. The [operating guide](../operations.md#claude-code-subscription) gives the timing and manual fallback, and [offline fixtures](../../crates/runtime/src/providers/usage/claude/refresh/tests.rs) cover the distinction between a quota observation and a billing settlement. A real client returning a usable quota event during catalog discovery remains unverified.

### Check the Cursor adapter without an account

Run from a fresh private copy of the Core sources. The installer and the SDK checks use separate test processes. The test's fake account never contacts the provider. Warming the npm cache requires access to the pinned public dependencies.

```sh
python3 -B -m unittest discover -s scripts -p test_install_cursor.py
cargo test --locked -p kithrail-providers cursor
cd workers/cursor
npm ci --ignore-scripts --no-audit --no-fund
npm run build
npm test
```

On 24 December 2026, a fresh offline npm install passed 14 adapter tests, two local SDK startup probes and three separate Python installer tests. The [official SDK reference](https://docs.grok.com/build/agents-window/sdk/typescript) distinguishes a fixed model from the router. Kithrail filters `auto-smart`, `auto` and `default`, Max-only models and models that default to Max. The node checks the current owner's catalog on the same credential before sending authorized work. Creation, the running job, model events and the final receipt must all agree where a selection is reported. Missing or conflicting identity cannot produce a successful turn.

The locked `@cursor/sdk` 1.6.0 local type definitions describe cache traffic within prompt tokens and reasoning within output. A receipt that itemizes cached tokens separately must reconcile exactly to its total. The adapter never adds reasoning twice. Negative, unsafe or contradictory counts reject the result. Missing usage remains unreported and cannot settle a delayed charge. These offline checks give no assurance that a particular plan covers a model or enforces the owner's budget.

### Reproducible checks

Run in a disposable checkout with a separate build target and no personal client sessions. Native VM tests require the matching private guest image and launcher produced by the [build instructions](../operations.md#build-from-source). The wallet fixture needs a second local process and a new private exchange directory. No wallet is required for the ordinary workspace tests.

The [offline dashboard suite](../verification.md#check-the-source-dashboard) uses a trusted source checkout, the separately verified daemon and a prepared private tool cache. It shares one Svelte build across ten fresh browser sessions and daemon profiles. A successful final JSON line records the daemon digest, overall time and per-scenario timings. On 2026-12-24 the command passed all ten scenarios in 198.290 seconds, including a fresh build from cached dependencies. The daemon SHA-256 matched the independent third package receipt before and after the test. Each case used a separate home and no existing account. These headless source checks simulate provider accounts and native prompts. Use the installation tests for the native shell and guest.

The source checks for [self-development](../verification.md#self-project-rehearsal) and parallel planning support `--decline-rewards`. This explicitly opts out on fresh test nodes. The check stops if the node has already made a choice or has active work. An offline daemon and a loopback daemon each created an ordinary project and retained that choice after a forced exit on 2026-12-24. The updated scripts passed 179 tests in a separate disposable profile.

```sh
cargo test --locked --workspace --no-fail-fast
(cd scripts && python3 -B -m unittest discover)
python3 -B scripts/verify_peer_restart.py --binary "$CURRENT" --initial 24 --rounds 8
python3 -B scripts/verify_peer_upgrade.py --previous "$PREVIOUS" --current "$CURRENT"
python3 -B scripts/verify_multiproject.py --binary "$CURRENT" --projects 36 --restart-every 12
python3 -B scripts/verify_scale.py --binary "$CURRENT" --plans 32 --recovery
python3 -B scripts/verify_snapshot.py --binary "$CURRENT" --peers --meter
python3 -IB scripts/verify_dashboard.py --binary "$CURRENT" --offline-suite --cache "$UI_CACHE"
python3 -B scripts/verify_dashboard.py --binary "$CURRENT" --scenario rewards --cache "$UI_CACHE"
python3 -IB scripts/verify_supervision.py --binary "$CURRENT"
python3 -B scripts/verify_dashboard.py --binary "$CURRENT" --scenario supervision --cache "$UI_CACHE"
python3 -B scripts/verify_dashboard.py --binary "$CURRENT" --scenario providers --cache "$UI_CACHE"
python3 -B scripts/verify_dashboard.py --binary "$CURRENT" --scenario farming --cache "$UI_CACHE"
python3 -B scripts/verify_dashboard.py --binary "$CURRENT" --scenario recap --cache "$UI_CACHE"
cargo test --locked -p kithrail-runtime --lib -- --ignored --exact tests::search::rejected_finding_before_repair
cargo test --locked -p kithrail-runtime --lib -- --ignored --test-threads=1 --exact tests::automatic_issue_is_planned_corrected_reviewed_and_lands_once tests::autonomous_publication_recovers_lost_merge
```

For interoperability set `KITHRAIL_PAIR_DIR` to an owner-only test directory and run `rewards::tests::objective::paired_wallet_work` with the matching test wallet or `tests::search::paired_rejected_finding` with its funding verifier. Use `KITHRAIL_TEST_FARM=1` and `KITHRAIL_TEST_ROSTER=1` when the other process also requests the private roster and independently signed observations. Those tests deliberately wait for a partner and never read an installed wallet. Keep test profile data, keys and signed exchange files out of the repository.

The optional `farm::tests::signed_farm_handoff` exercise uses `KITHRAIL_FARM_TEST` for its private directory and `KITHRAIL_TEST_FARM_MODE` for the exact mode. In paid modes the matching scheduler test supplies a disposable local wallet and signs the challenge. Core exports `registration.json`, `binding.json` and `inspect.json`. Set `KITHRAIL_TEST_FARM_STOP=1` only with a test scheduler that delivers a withdrawal marker after `accepted.json`. A stopped permit keeps its objective on hold until a fresh permit or explicit unpaid release.

To inspect a funded offer against an accelerated private network without dispatch, set `KITHRAIL_TEST_FARM_MODE=funded` and `KITHRAIL_TEST_FARM_BINDING_ONLY=1` in that exercise. Omit the daemon inbox and withdrawal flags. The test exits after the signed binding and inspection, requires no permit or active job and refuses an input lease. This switch exists only in the ignored test. Add `KITHRAIL_TEST_FARM_RENEWAL=1` to withdraw the first grant and review a fresh grant for the same project, signer, worker and wallet. `renewal-binding.json` and `renewal-inspect.json` carry the changed scope. The original permission remains invalid.

On 2026-12-24 the offline fixture issued two real device signatures for that same worker. The runtime refused the original lease after the owner renewed the grant, including after admission under the new grant. Both full and light readers recognized the changed scope and refused mismatched evidence in a private four-validator rehearsal. Separate accelerated settlement took 773.43 seconds. It exercised funding and return of the unused 0.02 test KITH reservation without dispatching work from the accelerated profile.

`trials::reports::study::tests::paired_benchmark_work` expects the matching private farming fixture and uses deterministic model results. The separately ignored `trials::reports::study::tests::public_trial_benchmark_work` requires the restricted `kithrail-model` executable next to the Rust test binary. Set `KITHRAIL_TRIAL_WORKER` to that absolute path. Without `KITHRAIL_PAIR_DIR`, it runs one real evaluation with a disposable test pairing. With an independent pairing fixture it runs two. Each evaluator may download up to 512 MiB of public weight data. No provider account, real wallet or project checkout is needed.

### Verify a private installation

Follow the [offline receipt procedure](../operations.md#verify-a-private-core-package-before-launch) with a separately trusted release checkout. The checker refuses missing pins, modified permissions, extra files, links, wrong catalogs and mismatched guest or source hashes. Standard private packages have no keys or user profiles. After independent verification, exercise the packaged daemon from the trusted checkout.

```sh
python3 -I -B scripts/verify_install.py "$PACKAGE" --headless --guest --baseline
```

The test uses a fresh profile and a synthetic repository. The development image is required for the baseline. It performs a real guest check when the machine supports the selected hypervisor. App signature validation, a production signing identity, external review and independent hardware testing remain separate release gates.

For a complete four-process review, use a verified installation with all four CPU models, a working guest helper and Git. Set `CURRENT` to its absolute `kithraild` path. Run from the trusted checkout or the verified package’s resources directory. The test does no downloads. By default it waits for inactivity. `--while-active` permits local generation during use in the disposable profiles. Other resource limits still apply.

```sh
python3 -IB scripts/verify_distributed_team.py --binary "$CURRENT" --separate-operators
```

The exercise assigns a distinct operator group to each of four private loopback daemons. Two reviewers and a model-free validator receive encrypted snapshots. Only the author has a checkout. The owner goes offline before approvals, then returns to reconcile the change. Four signed observations must agree on the approved proposal. The harness checks the patch, applies it only to its temporary Git fixture, records local adoption and runs a new guest baseline. Four fresh observations must identify the integrated revision and a validator must reject the previous statement as stale.

The temporary nodes opt out of rewards. No real accounts or remote publication are used. All four groups are simulated on one computer. This demonstrates the policy checks and process boundaries. Assess actual operator independence separately on distinct machines.

The signed private CPU build passed this four-process test on 24 December 2026 with `--while-active` in 550.863 seconds. Four local models registered. The author changed two files in a disposable railway project. The dedicated validator and two reviewers produced three distinct successful guest executions. The owner was offline for 396.946 seconds, covering both votes. A reviewer’s onboarding stopped when the CPU limit was reached, then recovered without an operator or a larger grant. All four daemons agreed on both stages, producing eight signed observations. The stale proposal proof failed against the new local projection. The post-adoption baseline passed with all four task views showing completion. The harness applied the authorized change to disposable local Git only.

The 2026-12-24 clean build used 619 source files, pinned offline dependencies, an empty Rust output directory, the independently pinned development disk with display support and four existing CPU model files. The native build took 16m33s, the guest 2m07s and the inference worker 18m49s. The dependency build emitted four deprecation warnings each in Candle and mistral.rs. The resulting 0.1.15 ad-hoc macOS package contained 109 files totaling 7,631,935,170 bytes, including 6,088,473,728 bytes of weights.

The source digest was `372658500955f1dca9afbce21a02951282ead0468749954a7ad99a13d9c44b23`. The receipt digest was `4c79faf6769313cd69fe444391e31c8ca2e31ebe9d74c713042143057da2f5f4`. These identify that temporary test build before the latest provider and local review changes. Never use them as trust pins for another build. The packaged calibration checker reproduced the original result. Relocation preserved the receipt and ad-hoc signature. Altering a single guide in a disposable copy caused rejection. The original verified again.

A second offline export on 2026-12-24 included the revised provider checks, review test controls and document discovery. It used 630 source files and a warmed dependency cache. Native compilation took 4m 38s, the cached guest target took 0.31s and inference took 7m 17s. Both snapshots identify as version 0.1.15. The second ad-hoc package passed strict signature checks, all 109 file checks and the packaged calibration replay. This exercise predates the subsequent farm clock, release confirmation and Claude quota changes.

The second source digest was `8d714c9689e283f2ff7dff3fa7736861f23658cbdee73f8783d28db70fb8b63b` and its independent receipt digest was `5d66e5d399a648d62f90d1c547b5142f1ca845d5bbea26cd8388f7cc0ff5cdc2`. The headless rehearsal below retained all 72 decisions through reopening in the second build, moving the helpers, restarting and restoring the encrypted backup. Identity, project grants, evidence and paused execution survived. These measurements describe temporary same-version snapshots and cannot establish signed distribution readiness.

A third offline export matched all 646 source files in the working tree at the time of the export. The non-desktop suite passed 578 tests with 102 opt-in tests excluded. All 173 script tests passed. Clippy denied warnings on the daemon, runtime, sync and storage targets. Svelte reported zero errors and zero warnings. The installed qualification checker reproduced the 144-case CPU report. Eight deprecation warnings came from the pinned Candle and mistral.rs dependencies.

With the existing private dependency cache, compiling the native programs took 5m 17s, the ARM64 Linux guest 0.28s and the CPU worker 7m 04s. The export, build, ad hoc signing, strict verification and report replay took 14m 31s. The 112 package files totaled 7,632,625,425 logical bytes including the four CPU models and the development image. The third source digest was `eaedad3153ef551b53e4ef51dc0260b17975eaa48bbbc513cb4a71951f77cabc`. The independent receipt digest was `8872801de73dcadb5feb01ce914e5f77e75b7f6aa1c604236782c88d45f3161e`. These are private test measurements. Use an independent pin for every installation.

The third package passed the headless installation exercise in 184.92 seconds. All four models were verified before creating the profile. Declining rewards retained offline operation. Two private ARM guests booted in 5,551 and 5,304 ms with 512 MiB RAM and 128 MiB writable disks. Only loopback was visible and host markers, excluded files and profile variables were absent. A killed daemon left a diagnostic record but no accepted partial result. The guest bridge stopped in 60 ms. A CPU hold delayed model onboarding until utilization settled. Killing the temporary daemon during a draft stopped the worker in 60 ms. The interrupted attempt survived. The next attempt reached validation and review. An encrypted restore retained evidence and kept execution disabled.

Running the [independent recovery check](../verification.md#record-an-independent-core-reliability-check) against this package under isolated Python settings produced 66 signed decisions in 90.328 seconds on three loopback peers. The peers recovered from 22 interruptions, including seven full restarts. Maximum convergence was 493 ms. Storage peaked at 4,473,601 bytes. The 307,200-byte encrypted backup restored all decisions for the owner and rejected a different device. The verifier accepted the recorded trace only in short-test mode. A separate supervised stop survived two restarts and all 11 unauthorized requests were denied.

Using that installed daemon, three peers upgraded from 0.1.14 with all 12 decisions and confirmations and three earlier encrypted backups. A signed stop survived two restarts and 11 unauthorized requests failed. The 512-task test signed 19,358,720 bytes of criteria in 9.82 seconds. After steering and a crash, 514 tasks and the revised dependency reopened in 340 ms. Across 36 projects, 72 decisions converged after six restarts. Another exercise recovered 120 decisions through 24 restarts and three restores. The worst catch-up took 1.027 seconds.

The snapshot exercise preserved a 10 MiB rolling receive limit across a crash. The peak charge was 8,436,391 bytes over 145 samples, with the second chunk arriving at 85.63 seconds. The relay preserved 58,740,037 partial bytes across a further restart. A third peer recovered all 83,906,005 encrypted bytes without the originator. Retrying the completed local snapshot added zero bytes.

```sh
python3 -IB scripts/verify_install.py "$OLDER_PACKAGE" --headless --upgrade-to "$NEWER_PACKAGE"
```

The following additional check authorizes one local draft on the disposable profile even while the owner is active. It interrupts the test daemon during both guest validation and generation. It does not change the installed user's idle, temperature, memory or billing settings.

```sh
python3 -I -B scripts/verify_install.py "$PACKAGE" --headless --guest --baseline \
  --crash-guest --crash-worker --while-active
```

Two private 512 MiB guests booted in 5.482s and 5.320s. The guest saw only loopback and no host marker, profile environment or excluded file. An unavailable check blocked validation. The interrupted VM helper exited in 0.05s and only completed diagnostic checks survived. After a separate interruption the local worker exited in 0.06s, the old attempt remained suspended and a new attempt reached review. This diagnostic intentionally supplies no reviewers. Encrypted recovery kept evidence and identity, disabled execution and prompted for a new reward choice. No hosted account, live repository or wallet participated.

### Reproduce Linux checks from a Unix build host

Use a disposable test source tree, a private temporary area and a populated Cargo cache. Install Zig and the matching Rust musl target first. For the managed guest, use the project-built launcher and pinned development image. The runtime tests request a 3 GiB private disk to preserve their 2 GiB database safety floor. The other tests use the default guest limits. The peer exercise requires `qemu-system-x86_64` and the preverified x86-64 Alpine files from the guest builder. Its emulator has no network adapter. A local bridge connects only to the test peers.

```sh
python3 -B scripts/verify_linux_core.py guest --helper "$KITHRAIL_VM" --image "$KITHRAIL_IMAGE"
python3 -B scripts/verify_linux_core.py guest --helper "$KITHRAIL_VM" --image "$KITHRAIL_IMAGE" \
  --suite sync --suite providers --suite claude-code --suite inference --suite publisher --suite project
python3 -B scripts/verify_linux_core.py peers --cache "$ALPINE_CACHE" --rounds 3 --skew -90
```

Both commands build with `--locked --offline` and remove their temporary files on exit. Use `--suite store` on the guest command or `--exercise accounts` on the peer command to isolate one check. A separate Rust target sysroot can be specified with `--sysroot PATH` before `guest` or `peers`. A simulated x86 peer cannot qualify native KVM or hosted subscriptions.

On 2026-12-24, `peers --rounds 3 --skew -90` passed on emulated x86 Linux. Nine decisions converged through six restarts, 34 dropped packets and a 90-second clock difference. Revocation held. A synthetic subscription with three models and two projects reported 78 tokens in three calls, accepted a quota refresh, and did not redeem any resets. A separate four-slot trial reached two concurrent calls, lowered its limit to one during work and finished all three requests. Both account trials used zero external accounts.

### Dependency status

The local RustSec snapshot on 2026-12-24 reported zero vulnerable packages in both lockfiles after the k256 update and [postcard source pin](../THIRD_PARTY.md). The workspace retained unmaintained warnings for chrono, proc-macro-error, zbus_names, zvariant and zvariant_derive. The latter three are inactive in the checked x86-64 Linux dependency tree, which uses dbus-secret-service. The model worker retained unmaintained chrono, fxhash, number_prefix and paste warnings. No advisories were suppressed. Recheck the lockfiles and upstream replacements before distribution. Registry checks and unit tests cannot replace an external security review.
