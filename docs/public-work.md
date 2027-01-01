# Pick up public tasks from approved owners

A device owner can let one free local model propose changes for new projects without joining each by hand. Pickup starts disabled. The device trusts only the publisher keys the owner verified and approved. No public directory, subscription, spending permission or wallet is needed for volunteering.

A project owner must still authorize the recipient. The invitation gives the recipient access to the **project history and shared snapshots** until membership expires or an earlier revocation arrives. Use a separate public project containing only data suitable for the invited operator. The recipient shares its device identity, the approved agent profile, signed work and proposals with that project. Its other projects and local checkout paths stay outside the assignment.

## Review the device policy

Use a matching daemon and CLI revision. Install the [private Linux guest](operations.md), enable contribution and finish introducing a local implementation model. Get the full publisher device IDs through an independent trusted channel. Use `kithraild identity` to exchange public identities. Never take a publisher key solely from an incoming offer.

Create private files outside the checkout. On Unix use `umask 077` and fresh paths. Replace uppercase placeholders in this example policy with the verified publisher key and the local model binding ID. The example uses file delivery. For [private peer pickup](#private-peer-pickup), add the signed contacts before reviewing the policy.

```json
{
  "publishers": ["PUBLISHER_KEY"],
  "languages": ["python", "rust"],
  "licenses": ["Apache-2.0", "MIT"],
  "binding": "LOCAL_BINDING",
  "mode": "volunteer",
  "scheduler": null,
  "max_projects": 2,
  "max_snapshot_mib": 16,
  "hours": 48
}
```

```sh
kithraild public-work authorize --policy policy.json
kithraild public-work authorize --policy policy.json --approve APPROVAL
kithraild public-work status
```

Read the first command's model, shared profile, limits, physical budgets and payment terms before repeating it with the returned approval within two minutes. The daemon signs the policy and creates a new private inbox under its home. A changed model identity, profile, guest, device limits, model license policy or paid wallet binding stops authorization for that scope. Project focus, idle, operating and capacity rules continue to apply.

A policy selects 1–32 publisher keys, 1–32 exact project license identifiers, one local model and one payment mode. It lasts 1–720 hours and accepts 1–32 distinct projects over its lifetime. A snapshot can be 1–512 MiB at most, within the device's transfer, synchronization and storage limits. This is the maximum materialized input size. The usual device transfer and cache limits cover project synchronization itself.

The publisher signs the project license declaration. Confirm that the publisher is a reliable source for that information. The worker checks the declaration against the approved list and checks the model weight license separately. Supported language labels are `python`, `rust`, `go`, `javascript` and `typescript`. Each authorized writable file must exist and have a matching extension.

### Let the same project send another task

By default each project gets one listing. To allow a sequence, add `"max_tasks_per_project": 3` to the policy before reviewing and approving it. Choose 1–32 total listings per project, including the first. Earlier signed policies retain the one-task limit. The control center shows the approved limit and the number of listings received. Cancellations count toward the limit. Redelivery of the current listing uses no additional slot.

The publisher withdraws the previous outbox listing and queues a different single-task objective. Withdrawal alone cannot interrupt work. The previous task must already be complete, cancelled or superseded on the worker, with no live assignment or permit. The worker must have synchronized the next objective. The publisher, membership, project permissions, license, language and payment terms must still match. The repository revision can advance only along the project's verified integration history. This does not extend the grant or restore a revoked assignment.

Core checks the next snapshot and worker capacity again. Paid work keeps the old payment conditions and requires a distinct agreement and fresh permit. The previous scheduler inbox stops accepting work. A paused worker must resume before it can receive another task.

## Offer a task

On the publishing device, use a pinned single-repository public project with shared source, publication disabled and one ready routine task for the specified objective revision. Use explicit writable files and nonvisual checks. This pickup path excludes executable files, managed output, Git metadata, dependency installation, project tools and skills. The contributor prepares source edits inside a disposable guest. The project's independent validators run the checks on their own authorized nodes.

Verify the recipient's public identity. If it has no grant, the project owner can issue an untrusted executor membership for one day. This rotates the project policy. Do not enable publication or grant validation to the recipient. For projects with a [public review roster](project-controls.md), verify and assign the operator group before issuing the listing. The worker policy must last at least as long as the remaining grant.

```sh
umask 077
(set -C && kithraild invite PROJECT --recipient DEVICE_KEY --device device.json --role executor --days 1 --hours 1 > initial-invitation.json)
```

Prepare a private `offer.json` using the current project, objective, revision and recipient.

```json
{
  "project": "PROJECT",
  "objective": "OBJECTIVE",
  "revision": 1,
  "device": "DEVICE_KEY",
  "language": "python",
  "license": "Apache-2.0",
  "mode": "volunteer",
  "scheduler": null,
  "agreement": null
}
```

```sh
kithraild public-work issue --offer offer.json --output delivery.json --listing listing.json
```

The command produces a **private** recipient envelope using a fresh invitation for the current signed policy. It does not change membership. The listing expires with the existing grant in at most 24 hours. The optional separate listing omits the invitation and contact but still contains linkable IDs and commitments. Keep the entire delivery away from public indexes, chat and the payment scheduler.

## Private peer pickup

This optional route lets a worker request new offers before joining the project. The publisher and worker each need an active peer endpoint. Pair once per publisher and recipient, then queue future offers without transferring an invitation file by hand.

1. Independently verify the publisher and worker signing IDs. On the publisher, create a private contact addressed to the worker.

   ```sh
   kithraild public-work source --device WORKER_DEVICE_KEY --hours 48 --output source.json
   ```

2. Share `source.json` privately with that worker. It contains the publisher's network addresses, recipient and expiry. Keep it away from public indexes and payment schedulers. A contact grants no project access. The worker owner adds a `sources` array to the policy above and places the complete signed JSON object inside it. Keep the matching independently verified ID in `publishers`. Review the policy and authorize it with the two commands above. Omitting `sources` disables polling. Approving an earlier preview cannot enable a new contact.
3. On the publisher, prepare the same short-lived execution grant and `offer.json` described above. Queue the offer for that device. The optional `--listing` output contains only the signed listing.

   ```sh
   kithraild public-work queue --offer offer.json --listing listing.json
   kithraild public-work outbox
   ```

4. On the worker, check `kithraild public-work status`. The daemon polls one pinned source every 15 seconds in rotation, with an eight-second timeout. Only the authenticated recipient can fetch its envelope. The publisher verifies both device identities, the current grant, source revision and ready task. It creates the private invitation and contact at fetch time. The worker rechecks its current approval, focus, resource limits and signatures before saving the membership. Paid work still requires a separate valid permit.
5. To stop new fetches of an offer, use `kithraild public-work withdraw --listing LISTING_HASH` on the publisher. Already delivered or in-flight invitations can still take effect. Revoke the project grant separately to withdraw access. Pausing pickup on the worker also stops peer pickup.

The publisher stores at most 64 unexpired listings, with at most 32 for a recipient and one per recipient and project. Repeating identical terms preserves the original listing ID. A changed listing requires withdrawing the old one first. A worker can pin up to eight contacts, one per publisher, within the 16 KiB policy limit. Contacts last 1–720 hours. An expired contact or a moved endpoint can require a newly signed contact and a fresh policy review. Existing local assignments remain subject to their own deadlines.

A poll discloses the worker's signing and transport IDs and previously received listing hashes for that publisher only. No offer, invitation or project list is broadcast. Each reply carries at most one 256 KiB envelope. Device transfer limits still apply. Ordinary restarts preserve the queue. Restoring a backup or replacing the defining machine clears the queue and pickup consent.

## Private file delivery

Use an authorized private transport to put the envelope in the recipient's active inbox using the exact `<listing hash>.offer.json` filename printed by the publisher. The daemon polls every three seconds. Only the recipient should have filesystem access. The inbox accepts regular owner-only files up to 256 KiB, with at most 256 directory entries. It retains originals for inspection. The signed listing is limited to 4096 bytes. An existing project, a previously used paid agreement or a conflicting repeat cannot overwrite local access. The protected record retains up to 256 distinct project IDs per device profile.

For a single delivery or a diagnostic error, the recipient can submit the same private file directly.

```sh
kithraild public-work receive --input delivery.json
kithraild public-work status
kithraild status --project PROJECT
```

After accepting a listing the daemon waits for the signed project records and snapshot over normal peer synchronization. An online publisher includes its signed contact. Core saves the signed contact with the membership and retries interrupted setup after restart, even if the original envelope is gone. An offline delivery can use separate authorized synchronization or a repeat of the same signed listing with its valid invitation and a publisher-signed contact. A repeat cannot replace an existing manual pairing or create another assignment. Only the pinned agent and listed task can run. Changed policy, source, task or objective revision blocks that listing. A proposal still needs the project's independent validation, review and separate publication authorization.

## Let the scheduler pace volunteer work

The default volunteer policy starts eligible work directly. These starts are outside a Farming allocation. To include a public volunteer listing in the scheduler's open share, set `"mode": "volunteer"` and replace `"scheduler": null` in **both** the publisher's offer and the worker's policy with the same independently verified scheduler public key. Use a signer separate from the publisher and the participating device. Leave the offer's `agreement` null. You can also set `"watch_permits": true` on the worker policy to receive scheduled starts automatically.

Review the new policy and approve it before accepting a matching listing. Each worker profile can have one public pickup policy at a time. It can still schedule work on already joined projects. A scheduled volunteer needs no wallet and earns no KITH. A publisher cannot turn direct pickup into a scheduled assignment by changing its offer.

Wait for `permit_required` under `kithraild public-work status`. Export the two records below to private files outside the checkout. Both contain identifiers. Keep the invitation, transport ticket and project data private.

```sh
kithraild public-work binding --project PROJECT --output public-binding.json
kithraild farm inspect --project PROJECT --objective OBJECTIVE --agent AGENT --kind implement --mode volunteer --output inspection.json
```

Use the signed listing, exact owner grant and inspection to prepare a volunteer offer in the private scheduler. The worker checks the scheduler, listing and project revision again at dispatch. Submit the resulting signed permit with `kithraild farm submit --permit permit.json` or use [automatic pickup](#optional-automatic-permit-pickup). The assignment stays on hold through a missing permit or restart. A fresh permission is required to resume. Payment terms from a funded assignment cannot be reused for volunteering.

## Paid private-test assignments

When preparing a shared bounty, the project owner can run `kithraild public-work describe --project PROJECT --objective OBJECTIVE --revision 1` before signing the job. Copy the returned `work` digest into the job and use the signed job ID as the listing's `agreement`. Recheck the work digest when issuing the listing. The description contains no invitation or permission to execute.

Use an already paired disposable private-test wallet. Select `funded` or `reward` in both files and specify the same independently verified scheduler public key in both. The publisher must supply `agreement` as the 64 lowercase hexadecimal characters of the pre-agreed terms commitment. The scheduler key must differ from both the publisher and the receiving device. Review consent to register the worker locally for payment. No wallet transaction or spending approval occurs.

The daemon installs a durable payment hold with the project assignment. Export the public binding alongside the usual signed payment inspection. This example uses manual permit submission for a funded implementation. For issuance, select `reward` and provide the required independent objective evidence.

```sh
kithraild public-work binding --project PROJECT --output public-binding.json
kithraild farm inspect --project PROJECT --objective OBJECTIVE --agent AGENT --kind implement --mode funded --output inspection.json --binding payment.json
kithraild farm submit --permit permit.json
kithraild farm status
```

The approved scheduler separately verifies funding or reward eligibility and issues a signed, short-lived permit. The public binding contains the signed listing and the base inspection scope. The final permit also commits to the listing hash and agreement. A listing by itself cannot start paid work. A missing or expired permit, wallet change, interruption or failed verification leaves the hold in force. Volunteering never earns retroactive rewards.

### Optional automatic permit pickup

Add `"watch_permits": true` to the **device policy** before reviewing a scheduled volunteer, funded or reward policy. Omitting the field keeps manual submission on scheduled listings. Direct volunteer pickup has no scheduler and cannot enable it. Check `permit_pickup` in the preview. Enabling it allows a local health report, signed assignment proposals and project-scoped stops. It grants no financial signing, provider access, publication or spending authority.

1. After enrollment, run `kithraild farm status`. Match the project, mode and exact scheduler key in `grants` and use its `inbox.folder` beneath the daemon home. Each grant gets a separate private folder. Keep that folder distinct from the public offer inbox. Never give a remote scheduler direct access to the device or its home directory.
2. Use the binding and inspection exports above. The approved scheduler verifies the assignment and any payment agreement before issuing the permit. For automatic delivery, skip `farm submit`. A trusted local transport can read the grant's `health.json` for availability, load, memory, idle time, power and thermal information. Publish the signed JSON atomically as `<nonce>.lease.json`, at most 4,096 bytes, accessible only to the owner. The nonce must match the signed permit. The permit lasts at most one hour and must expire by the grant and listing deadlines.
3. Check `farm status` for the active permit ID and inbox acceptance, stop and rejection counts. The daemon polls about once a second, records consumed nonces durably and quarantines rejected permits as `<nonce>.lease.rejected`. An empty owner-only `<nonce>.stop` takes precedence over delivery in the same poll. The inbox allows 4,096 entries and at most 2,048 pending messages. Unreadable controls in an otherwise active inbox pause public pickup for owner review.
4. After a pause or daemon restart, use the new grant folder and obtain a fresh inspection and permit. Pending files in a retired directory are left for local inspection. They cannot resume work. The payment hold remains in force.

## Pause or stop

```sh
kithraild public-work pause
kithraild public-work resume
kithraild public-work revoke --project PROJECT
kithraild public-work revoke
```

Use **Control center → Public task pickup** to monitor the device or pause all public pickup. Use the CLI above to resume or revoke. Pause cancels active public work. Resume checks the original policy and expiry again. A paid job still needs a fresh permit. Revoking one project or the entire policy disables future dispatch for those entries. This does not erase project history or revoke a remote membership. The project owner can revoke the grant separately. Restoring a backup or replacing the defining machine clears standing consent.

## Reproduce the checks

```sh
cargo test -p kithrail-runtime --lib farm::public::tests
KITHRAIL_IMAGE="$IMAGE" KITHRAIL_VM="$BIN/kithrail-vm" \
  cargo test -p kithrail-runtime --lib farm::public::tests::signed_public_inbox_enrolls_and_submits_in_a_private_guest -- --exact --ignored --nocapture
```

The first command checks the signed compatibility vectors, consent, loopback pickup before membership, contact recovery, permit holds, replay, cancellation and restart behavior using disposable stores. Run `cargo test -p kithrail-sync --lib offers::tests` for transport signature and freshness checks. The second command requires a working private Linux guest with Python 3.12.16 and protected input monitoring. It runs three independent fixtures with a scripted local provider. All three must pass under the same test name.

- **Volunteer pickup passed.** A wallet-free device receives the signed offer through its private file inbox and sends one signed proposal back to the publisher.
- **Scheduled volunteer pickup passed.** The worker declines rewards, retrieves the listing over authenticated loopback and waits for a matching permit. It returns one proposal and rejects replay after restarting.
- **Funded pickup passed.** A worker paired to a disposable test wallet fetches the offer from an approved publisher over authenticated loopback before joining the project. The dispatcher must stay idle with no permit and with a permit signed by a different scheduler. A matching short-lived permit admits one proposal. The publisher retrieves the proposal and its artifact over the same peer protocol. After a restart, the worker must retain the funding hold and reject a new permit that reuses the earlier ID.

Each fixture checks that guest scratch storage is empty, the proposal still needs independent checks, and no publication or reward receipt exists. The funded fixture exercises Core’s admission rules with a synthetic agreement. It performs no settlement, transfers or external account calls.
