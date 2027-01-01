# Kithrail v2 scope

**Status · Product direction with an active mobile side objective.** The [v1 release gates](verification.md#stable-release-gates) remain separate. The iOS and Android work includes on-device agents, peer collaboration and private Kithrail Network verification. The wider public directory and account proposals remain future work.

## The experience we want

I can keep sending ideas to several projects from my phone. If one needs my input, the agents keep working on the others. When I come back, I can see what changed, what passed, who helped and which decisions still need me.

I can also find a project that needs my skills or spare compute, help on my terms and earn credit for a verified contribution. My own projects stay private.

**No central Kithrail service is required.** Two people who exchange an invitation should be able to collaborate even if every public directory, relay and rewards service disappears.

## One person, several devices

Today each installation has a [device identity and project grants](security.md#keys-and-replication). In v2, a personal account links devices while retaining those independent grants.

| Action | Proposed behavior |
| --- | --- |
| Create an account | Generate an identity locally. The public key identifies the account. Display names can change and need not be globally unique. Show a fingerprint so people can distinguish two accounts with the same name. |
| Link a phone or computer | The new device generates its own key. Scan a short-lived, single-use QR invitation, compare a code on both screens and approve the link from an authorized device. Both devices confirm the same keys. |
| Choose access | Show the projects and actions requested. A phone might read progress, submit objectives and pause work. Publishing, spending, enrolling other devices and running models each need separate authority. |
| Lose a device | Revoke its key from a remaining authorized device or through recovery. Peers apply the signed revocation as they sync. Rotate affected project keys. Previously disclosed data can remain on a lost device. |
| Recover an account | Keep an offline recovery key and an encrypted backup separately. Explain which keys, records and memberships can be recovered. Test restoration before relying on it. Without a recovery path there is no central password reset. |

Adopting an existing v1 installation should preserve its device key, signed history and current grants. Pairing must never copy a running device identity, Git credentials, provider tokens or a wallet secret. A second device belonging to the author cannot supply an independent vote on that author's work.

[Matrix cross-signing](https://spec.matrix.org/v1.17/client-server-api/#cross-signing) is a useful reference for separating a person’s identity from their device keys. The exact recovery and key rotation protocol needs review before implementation.

## iPhone, iPad and Android

Aim for the same outcomes as a computer using phone-appropriate controls. A phone can draft and review work offline, verify certified balances with a light client and coordinate isolated execution on an authorized computer. Keep wallet enrollment optional. The side objective tracks on-device functionality and evidence by platform in the companion Network repository's `docs/kithrail/MOBILE.md`. A successful desktop test does not establish phone support.

Build a mobile peer with a small encrypted local cache. Reuse the Rust event, permission and synchronization code. Evaluate [Tauri 2 mobile](https://v2.tauri.app/blog/tauri-20/) with native support for secure storage, pairing, sharing and app lifecycle events.

- **Capture work quickly.** Choose a project, describe the outcome, set urgency and submit. Keep unsent drafts private. Show the destination and audience before sharing.
- **Follow the queue.** Show progress across authorized projects, the next eligible work, blocked tasks, review requests and the last successful sync. Let a person revise an objective, reply to a question or inspect a patch and its evidence.
- **Show delivery honestly.** Distinguish *Saved on this phone*, *Received by a peer*, *Claimed* and *Running*. Retrying the same submission creates one objective. If access changed while offline, explain the rejection and preserve the local draft.
- **Steer remotely.** Sign only actions granted to this device. Show which peers acknowledged a pause and which are still offline. A pending pause cannot stop an unreachable machine.

Computers continue execution when the phone sleeps. Sync when the app opens and when the OS permits background work. [iOS limits continuous background execution](https://developer.apple.com/forums/thread/685525) and [Android Doze can suspend network access](https://developer.android.com/training/monitoring-device-state/doze-standby). Platform push notifications could be an optional convenience. Keep sensitive content out of wake-up messages and make every workflow usable without push.

### Small models on the phone

A phone should be useful even when every other peer is asleep. In airplane mode, I can type “boarding breaks when the train is full,” have the phone draft a bug report and suggest boundary tests, edit the result and queue it for my game project. When a computer acknowledges it, the phone can show who picked it up.

| Local option | What to evaluate |
| --- | --- |
| iPhone and iPad | Check [Apple Foundation Models](https://developer.apple.com/documentation/foundationmodels/systemlanguagemodel) for a ready on-device model and supported language. Explain when the device is ineligible, Apple Intelligence is off or the model is still preparing. |
| Android | Check [Gemini Nano via ML Kit and AICore](https://developers.google.com/ml-kit/genai/prompt/android/get-started) at runtime. Distinguish ready, downloadable and unavailable. Respect [foreground restrictions and quotas](https://developers.google.com/ml-kit/genai). |
| Optional downloaded model | Benchmark small quantized models on real hardware. Start with Qwen3 0.6B from the [signed model catalog](operations.md#carry-a-model-to-an-offline-peer) as a candidate. Check license, signature, file hash, available storage and peak memory before enabling it. Show the download size and let the owner remove it. |

**Personal use and shared compute are separate settings.** Start with interactive local help for classifying tasks, drafting acceptance criteria, finding related notes and summarizing a cached discussion. Mark stale context and let the person review any draft before sharing it.

A phone owner could also opt in to short, authorized tasks for specific projects while the app and model allow it. Advertise only measured capabilities. Limit context, tokens and runtime. Offer charging-only and Wi-Fi-only settings. Stop on thermal or memory pressure, low battery, owner cancellation or loss of execution permission. Release interrupted claims so a computer can continue from the last shared checkpoint. Keep arbitrary repository commands, builds and privileged tools in isolated computer guests.

Show whether a request will run **on this phone** or **on an authorized peer**. Never silently send a local request to a peer or paid provider. If no model is ready, preserve manual entry, local search and offline queuing.

## Spaces, projects and discovery

A **space** groups people and projects. Owners can create a space offline, register projects in it and choose categories for each. A project's visibility and access are independent of the parent space.

| Visibility | What other people see | How to join |
| --- | --- | --- |
| Private | No public listing, membership, category or activity | Receive an invitation from an authorized member |
| Public listing with private work | An owner-approved description, categories, requested help and contact method | Request access to a particular task or project |
| Public project | The listing and material the owner explicitly publishes | Follow public updates or offer help. Writing, reviewing and publishing still require grants |

Owners sign listings with a revision and expiry. Peers exchange them by direct link, QR code or optional community indexes. Each device can browse its local index by category, language, tools, hardware, availability and reward eligibility. Search results cover what that peer has learned. There is no authoritative global list or unique-name registry.

Prefer direct peer connections. Offer a direct-only setting and optional [iroh relays](https://docs.iroh.computer/concepts/relays) that groups can run or replace. Relays forward encrypted traffic and can observe connection metadata. They have no authority over identity, membership, work or rewards. If no route is available, keep changes queued. Expired or withdrawn listings should disappear from cooperating indexes. Public copies may persist elsewhere.

## Helping another project

For example, a studio lists **Godot · Rust · gameplay testing**. It needs a Linux worker to reproduce a boarding bug. A volunteer offers two cores for an hour on AC power. The studio shares a small reproduction fixture. The volunteer's node runs it in a private guest and returns a signed report. An independent reviewer repeats the failure. The studio credits the volunteer without giving them its game repository.

Before accepting work, show both parties what files, tools, model access, compute, network transfers and time are involved. Node owners can decline, set limits, stop or leave. Untrusted public work needs stronger isolation and abuse testing than a [known private team](security.md). Existing project grants, review thresholds, publication rules and spending limits still apply.

## Contribution history and optional crypto rewards

Start with verifiable contributions. Keep ordinary collaboration available without a wallet, token or payment.

1. **Define the offer before work starts.** Name the outcome, checks, eligibility, reviewer requirements, reward terms, duplicate policy and dispute window. Examples include an accepted change, a reproducible defect or a review that catches a regression.
2. **Record the result.** Link a signed receipt to the project, task revision, contributor, accepted result and independent evidence. Count a result only once across retries and partitions. Credit distinct useful discoveries separately. Keep private evidence within its project.
3. **Test the incentives without money.** Track contribution history by project and skill. Exercise self-review, duplicate submissions, fake identities, reciprocal approval rings, reverted work and contested attribution. Avoid rewarding raw tokens, hours online or unverified output.
4. **Explore an opt-in crypto pilot.** Test reward settlement with assets that have no monetary value first. Keep wallet keys separate from account and device keys. Show the recipient, amount, fees and finality before authorization. Reconcile ambiguous payments before retrying. Agents cannot move funds or increase spending authority on their own.

The first implementation includes [signed, wallet-free contribution receipts](contributions.md). A separate Rust workspace, **Kithrail Network**, exercises permissioned consensus, private report commitments, test bounties, challenges and recovery using zero-value test units. Linking a project is optional. App receipts carry no payment authority.

No production chain, currency, token issuance, exchange rate, custody model or live payout is selected. Before any real-value pilot, settle funding, abuse controls, privacy, disputes, security review and applicable legal and distribution requirements. Earning credit never confers project authority.

## Proposed rollout and acceptance checks

| Order | Demonstration |
| --- | --- |
| 1 · Accounts | Pair a Mac and phone offline, reject an invitation replay, revoke the phone and recover on a replacement. Confirm no extra project grants appeared. |
| 2 · Mobile work | Queue ten objectives across three projects from iOS and Android. Disconnect, reconnect and verify exactly one copy of each. Block one task, keep unrelated work moving and confirm pause acknowledgments. |
| 3 · Phone inference | On a supported iPhone and Android phone, draft a task offline with all peers asleep. Verify no prompt leaves the phone. Interrupt a shared job, recover on a computer and test manual entry on an unsupported device. Measure quality, memory, speed and battery use. |
| 4 · Discovery | Publish a categorized space with a private project. Find the listing from another peer without exposing the private project. Remove the index and relay and repeat direct collaboration on a reachable network. |
| 5 · Contributions | Complete the isolated volunteer example. Reproduce the evidence, resolve competing claims and show exactly one receipt per accepted contribution. |
| 6 · Reward experiment | Simulate a lost settlement response, a fraudulent review and a dispute. Demonstrate no duplicate payout or unauthorized spend. Decide whether a real pilot is justified. |

## Decisions still open

- Which phones and model sizes meet the quality, responsiveness and battery targets for each task?
- Which devices may approve new devices? Should recovery also support a quorum of trusted people?
- How should communities moderate listings and handle spam without giving one directory control over discovery?
- Which public tasks can be shared safely with an unknown operator? Who settles disputes between projects?
- Who funds rewards, and how should credit be split among an author, a tester and a reviewer?

The previously discussed **shared agent workspace** remains a separate visual idea. It could show each permitted agent working, waiting, sleeping or offline from replicated activity. Mobile collaboration and account recovery can ship independently of 3D characters or a shared scene.
