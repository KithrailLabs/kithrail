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

## Reproduce the integration test

```sh
cargo test --locked -p kithraild --test contribution
```

The tests create isolated stores with synthetic work. They check that a blocking review survives an event replay and still prevents acceptance. They also drive the daemon over its private Unix socket, verify rejection of altered content, reopen the result and check offline verification. For interoperability testing, set `KITHRAIL_TEST_RECEIPT_OUT` to a new private filename in a temporary folder. Only the fresh synthetic receipt is written there.
