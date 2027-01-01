# Signed contribution receipts

A receipt lets a project member preserve what a Kithrail device observed about a particular proposal, including an objection or a blocking review. It works without a wallet, validator, paid model or settlement connection. Creating one leaves the task, review decisions, permissions and spending policy unchanged.

## Find a proposal

Run the commands against a daemon built from the same revision as the CLI. Use your usual `--home` or `KITHRAIL_HOME`. Replace the uppercase placeholders with IDs from your private project.

```sh
kithraild contribution list PROJECT
kithraild contribution list PROJECT --after LAST_CANDIDATE
```

Each page includes up to 50 candidates in ID order. Use the returned `next` value to continue. The listing shows the review gate, whether the revision is still current, the contributions made and the number of missing local object references. That count covers the candidate artifact and distinct check proofs. It measures availability on this device. Reproducing the checks is a separate step.

## Export privately

Choose a new path in a private directory outside the checkout.

```sh
kithraild contribution export PROJECT CANDIDATE --output "$PRIVATE_DIR/work.receipt"
```

The daemon checks active membership and builds the statement from its accepted local event history. The caller cannot supply a vote, a gate, a replacement issuer or a payment instruction. The CLI checks the signature, creates a file with owner-only permissions and refuses to replace an existing file.

The receipt contains the observer's public signing key, a project scope, work and proposal commitments, the review gate, a count of repository receipts, and per-participant evidence commitments. Contribution kinds distinguish authorship, check results, approvals, objections, blocking reviews and visual review decisions. Project-scoped participant IDs let an authorized reader correlate contributions within the project. The observer key can link observations across projects. Keep receipts private.

The receipt omits source, project titles, file paths, names, provider identities, review prose and credentials. Retain the actual evidence with authorized peers. The compact file cannot restore it.

## Verify what the observer signed

Obtain the expected observer key and scope through a trusted project channel. An identifier copied from an untrusted receipt cannot establish its own authority.

```sh
kithraild contribution verify "$PRIVATE_DIR/work.receipt" --issuer ISSUER --scope SCOPE
```

This works with the daemon stopped. It verifies the typed statement and Ed25519 signature. It cannot establish that a proposal remains current. To require agreement with an authorized local view, supply both project and candidate IDs.

```sh
kithraild contribution verify "$PRIVATE_DIR/work.receipt" --issuer ISSUER --scope SCOPE --project PROJECT --candidate CANDIDATE
```

The second command fails for changed evidence, a changed gate, a different candidate, a superseded task or a reopened result. Another enrolled observer can compare the same history. Once it receives a revocation it can no longer list, compare or export project observations. A valid historical signature remains useful for explaining an earlier decision.

`checked_local_projection` means that the local signed history was compared. A device can have that history while still missing an artifact. The CLI always returns `checks_reproduced: false` and `payment_authorized: false` for these observations. Use `list` to see missing evidence and run the original checks separately.

- `approved` records that the review gate passed. Publication still follows the project's normal authorization and repository checks.
- `published` is also used for accepted local decisions. Check `repository_receipts` and the original integration evidence before claiming a repository merge.
- `adopted` records an external integration. `stale` covers reopened and invalidated candidates.
- A blocking review is an observation. Independent reproduction and any disputes determine whether the finding earns additional credit.

## Optional Kithrail Network experiment

The separate Kithrail Network testnet can verify the same file. An explicitly linked test project can store an encrypted private copy and anchor a scoped fingerprint. The testnet never receives this device's signing secret. Anchoring has no effect on project authority, agent selection, payment or integration. The app has no ledger dependency, and the daemon never dispatches receipts to a network automatically.

## Objective observations

Use a dedicated test project and ask every participant before sharing an observation outside the project. A project member's candidate receipt expresses one observer's view. The optional objective exchange requires independently signed observations about the same complete result.

1. Pause the project, disable publication, [verify the operator groups](project-controls.md#assign-independent-operators) and resume. The roster must include the owner and at least four distinct eligible operators. The statement supports up to 128 device identities. Devices under common control count once.
2. Have the owner export the brief before any external funding. The brief binds the project scope, instruction revision, goal, policy and operator mapping. Review it over a trusted channel and agree on the exact deliverable. Keep it private.
3. The optional testnet returns a request fingerprint. Share that exact value with the authorized observers. Run the work through the normal development and review gates. Nothing in this exchange grants compute or publication.
4. Each observer synchronizes the project and reruns the local evidence inspection before signing. Use a separate output filename on each device. A missing proof, a changed policy, an incomplete task, an open finding challenge or a conflicting reviewer blocks a complete observation.
5. Transfer only the signed files to the authorized recipient through a private channel. The recipient checks the signatures against the agreed owner, roster, challenge and result. Recheck the current project before integration. A valid signature by itself cannot prove that a reviewer was honest or that an observer is still authorized.

```sh
kithraild contribution brief PROJECT OBJECTIVE --output "$PRIVATE_DIR/brief.json"
kithraild contribution attest PROJECT OBJECTIVE --challenge REQUEST --output "$PRIVATE_DIR/observation.json"
```

A single task can be attested as a verified proposal. A multi-task objective requires all deliveries to be integrated or accepted documents. An observation covers at most 128 tasks and is subject to the private export size limit. It distinguishes repository integration from proposal acceptance. It does not claim deployment.

These files disclose device keys **only in public form**, operator relationships, commitments to work and evidence, findings and voting information. A recipient may correlate them with other records. They omit code, project names, instruction text, raw evidence and provider credentials. Keep the actual proofs on authorized peers and in backups. They are needed to reproduce a finding or contest its credit.

### Funded public tasks on the private testnet

For a single funded [public task](public-work.md#paid-private-test-assignments), save the signed listing with `public-work issue --listing` or `public-work queue --listing`. Share that standalone file privately with the observers. Never send the recipient's invitation envelope to observers or the scheduler.

The owner exports the brief before funding. Use at least four independent trusted operator groups including the owner. The listed author needs an additional group under separate control. This author can sign for their own implementation only. They gain no review, validation or publication rights.

```sh
kithraild contribution brief PROJECT OBJECTIVE --public-listing "$PRIVATE_DIR/listing.json" --output "$PRIVATE_DIR/brief.json"
```

After independent validation and review, the publisher records the external adoption. Synchronize the history, then have the owner, author, validator and reviewers each sign the same challenge on their own device with the original listing. Finish before the listing or execution grant expires.

```sh
kithraild contribution attest PROJECT OBJECTIVE --public-listing "$PRIVATE_DIR/listing.json" --challenge REQUEST --output "$PRIVATE_DIR/observation.json"
```

The author and validator also export matching candidate receipts. For this route the signed evidence covers the externally adopted commits, the gate is `adopted`, and `repository_receipts` is zero. An approved proposal alone cannot qualify. Dispatch, escrow and payment retain their separate authorization checks.

## Reproduce the integration test

```sh
cargo test --locked -p kithraild --test contribution
```

The tests create isolated stores with synthetic work. They check that a blocking review survives an event replay and still prevents acceptance. They also drive the daemon over its local control channel, verify rejection of altered content, reopen the result and check offline verification. For interoperability testing, set `KITHRAIL_TEST_RECEIPT_OUT` to a new private filename in a temporary folder. Only the fresh synthetic receipt is written there.
