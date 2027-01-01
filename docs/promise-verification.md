# Test the ten promises

Start with [the product goals](product-promises.md) and [project controls](project-controls.md). Each row describes a failure someone can introduce and a result they can inspect. The fixtures use disposable projects. A scripted provider exercises orchestration. Only the separate model rehearsals measure actual generation. [Release gates](verification.md#stable-release-gates) cover the remaining live services and hardware.

## What the private trials established

Four local models worked on a disposable issue against Kithrail's own code while every validator was stopped. Three isolated checks and two independent approvals produced one local integration even after the first merge reply was lost. An optional, separately verified private claim followed later. In a separate test, all four models approved an unsafe example. Automatic recommendations were withheld. Passing one project trial cannot qualify a reviewer for arbitrary work.

Read the [Core results and remaining gates](kithrail/CORE.md#evidence-and-remaining-gates) before enrolling a project. In the separate KithrailNetwork checkout, `docs/kithrail/RELEASE_REPORT.md` records the complete private exercise, known limitations and reproducible commands. No external account or real funds are required for these checks.

## Try each promise

| Promise | Exercise | Evidence to check |
| --- | --- | --- |
| 1. Give it an objective and walk away | [Interrupt a shared allowance](../crates/runtime/src/tests/mixed.rs) and [lose the publisher's reply](../crates/runtime/src/tests/publication.rs). | A hold remains for an uncertain charge. Another authorized worker continues. Three peers recover the same revision and a single merge. |
| 2. Trust completed work | [Submit a faster search with unstable ordering](../crates/runtime/src/tests/search.rs) and a misleading passing report. | A private rerun blocks the first change. A new proposal preserves the complete order. The validator and two independent reviewers measure it again. An altered base requires fresh verification. |
| 3. Delegate model choice | [Vary available memory, disk and peer coverage](../crates/runtime/src/trials/team.rs), [send the same signed report to two profiles](../crates/runtime/src/trials/reports/panel.rs) and [restrict model licenses](models.md). | One device has exactly the requested memory after its reserve. The other falls one MiB short. Both show their local reason and refuse disallowed licenses. Disconnected peers retain their history. |
| 4. Preserve decisions | [Recover the search project](../crates/runtime/src/tests/search.rs) after a provider handoff and reload the encrypted database. | The replacement receives the tie-ordering rule and failed query. Search retrieves the decision. Both proof objects open after recovery. |
| 5. Retain control | [Resume device use](../crates/runtime/src/tests/volunteers.rs), revoke a grant and compare peer receipts. | A running job stops without signing a partial result. The owner's unsaved edits remain untouched. Signed delivery and local file checks are shown separately. |
| 6. Reward useful outcomes | [Reproduce a rejection](../crates/runtime/src/execute/findings.rs) in a separate guest. Challenge the finding and resolve it. | The finder, witness and author have distinct records. Open disputes suspend credit. Replays add no credit. The optional testnet checks fixed reward pools across ten equivalent tickets. |
| 7. Keep technical authority independent of wealth | [Group several devices under one operator](../crates/runtime/src/independence.rs). Exclude a conflicted operator. [Recheck local coverage](../crates/runtime/src/tests/coverage.rs) after each policy change. | Additional devices cannot fill another independent seat. Neither setup nor model recommendations can count local models as separate operators. Authorization and technical scoring take no wallet, stake or balance input. The settlement experiment runs in a separate repository. |
| 8. Make model reputation evidence-driven | [Delay a fourth independent benchmark](../crates/runtime/src/trials/reports/panel.rs), replay the other three and [leave the picker open](../desktop/tests/discovery.mjs). | A perfect median cannot hide a known unsafe approval. The same weights disappear from recommendations, stale team setup fails and resolution needs two fresh independent tests. |
| 9. Make participation easy | [Offer one idle guest](project-controls.md#offer-a-guest-for-an-hour) and resume activity in the middle of model output. | The first reviewer issues no vote. Its private checkpoint stays local. A second authorized peer runs fresh checks and records its own assessment. The device owner can end the offer without a wallet. |
| 10. Keep work independent of settlement | Run search alone and then use the [private observation exchange](contributions.md#objective-observations) with a disconnected settlement service. | The app retains the verified result and runs a model benchmark independently. The separate local testnet reconciles the signed request once, replays the result twice and clears the test escrow. |

The [private network exercise](peer-trial.md#interrupt-a-private-ethernet-segment) separates an owner from two contributors and tests revocation across two shared projects. The [broad objective exercise](../scripts/verify_parallel.py) accepts `--broad --interrupt` to require model planning, concurrent writing, a lost worker and a reviewed handoff. Both use temporary profiles. Neither requires a settlement service.

In the broad objective test, `concurrent_writers` counts two devices only when the owner's same active attempt appears before and after observing the other device writing a different section. The interrupted attempt must have its own saved checkpoint. The separate `writers` count covers the final accepted sections. One writer can finish both sections after a handoff.

For an issue that changes Kithrail itself, the [four-operator rehearsal](verification.md#self-project-rehearsal) captures signed observations before and after a local merge. It tests a separate validator and two reviewers. The same project, instruction and operator groups must appear in both stages. A change can have two approvals while it is still waiting for the publisher.

## Reproduce on a trusted development machine

Use the [verification setup](verification.md#repeat-the-tests), a private temporary directory and a separate build directory. The VM cases require a signed or locally approved guest helper and the matching image. The model cases also require the approved CPU worker, weights and a compatible second reviewer via `KITHRAIL_PLANNER`. Keep the disposable profile separate from your usual daemon. Use the exact filters to avoid launching unrelated tests.

```sh
cargo test --locked -p kithrail-runtime --lib trials::reports::panel
cargo test --locked -p kithrail-runtime --lib independence::
cargo test --locked -p kithrail-runtime --lib outcomes::tests::
cargo test --locked -p kithrail-runtime --lib tests::review_retry::
cargo test --locked -p kithrail-runtime --lib -- --ignored --exact tests::parallel_edits_are_rechecked_after_one_lands
cargo test --locked -p kithrail-runtime --lib -- --ignored --test-threads=1 --nocapture tests::volunteers::
cargo test --locked -p kithrail-runtime --lib -- --ignored --test-threads=1 --nocapture tests::search::search_rejection_credit_handoff_and_recovery
cargo test --locked -p kithrail-runtime --lib -- --ignored --test-threads=1 --nocapture tests::mixed::mixed_team_keeps_working_with_an_unsettled_planner
```

The volunteer tests include two interruptions during one local review. The node must wait for fresh, low CPU and GPU readings before changing reviewers. Only the replacement signs a vote, after its own guest checks. The test checks that no charge or failed assessment was attributed to the interrupted reviewer.

The parallel edits test opens two routes in a disposable repository. Both proposals pass against the same original timetable. The report keeps them separate. Integrating the first invalidates the other proposal. The agent reapplies that edit and obtains new validation and two new reviews against the revised base. All three fresh checks must show both routes opening at six. The final report must verify both integrations and leave deployment unobserved.

The [search fixture](../examples/search) deliberately slows its baseline to make the performance threshold deterministic. Its 1,000 ordered queries and protected checks test enforcement and correction. Their timings cannot predict application speedups. The first search test uses scripted provider answers, real isolated runs, encrypted peer traffic and a restored backup. The separate outage test requires a cooperating test network process and its own private exchange directory. Leave that test disabled in a standalone app run.

Follow [the self-project rehearsal](verification.md#self-project-rehearsal) for a model-written change to a pinned copy of this repository. Its issue service and publisher are disposable. No real issue, provider account, protected branch or production release is touched.

For the controls, run [the headless dashboard harness](verification.md#check-the-source-dashboard) with `KITHRAIL_TEST_CONTROL=1` and a daemon installed next to the approved guest helper and image. It creates an offline example, reads encrypted objects, previews and ends a 15-minute offer, pauses the project, signs a new operator policy and verifies that no ordinary work or publication was enabled. The independent model report fixture uses `KITHRAIL_TEST_DISCOVERY=1` in a separate invocation.

## Limits of the evidence

Membership, software provenance and common control still require trusted human decisions. A signature binds a statement to a device. A real rerun is needed to establish reproducibility. A reviewer can also be wrong. Inspect raw evidence and use the challenge process when a finding is disputed.

The optional private testnet uses test units with no monetary value. It cannot change app permissions, rank an agent or initiate a real payment. Independent operators, external provider billing, public-network behavior and multi-day reliability require additional operational testing.
