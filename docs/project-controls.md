# Project controls

You can use all these controls without a wallet or a settlement service. Use a private project you control for the first exercise. Supply real IDs from your daemon in place of the uppercase placeholders. The command examples assume a trusted local `kithraild` serving your own profile.

To let a local model propose changes on new projects from verified publishers, see [Pick up public tasks from approved owners](public-work.md).

## Submit an objective with a local payment hold

An ordinary objective uses the existing project permissions. If this computer should wait for a paid assignment, set the condition **before** submitting. On a locally assigned project, choose **New objective → Provider work on this computer**. Choose **Wait for a KITH reward permit** for independently assessed work or **Wait for a project-funded permit** for agreed project funding. Review the instruction, then choose **Review and hold…** and confirm in the system dialog. You can also do this from a failed baseline. The shared objective contains the edited text and any goal, with no local transcript or payment condition.

**This hold applies only to this computer.** Other devices can see the objective and keep their own permissions. Coordinate their conditions before sharing if everyone needs to wait. Unrelated local work and independent checks keep their existing permissions. No wallet, registration or chain connection is needed to place the hold. A hold grants no work or spending authority and guarantees no payment.

For the terminal path, use a matching daemon and CLI. Replace `PROJECT` with the local project ID. The first command previews the request and creates nothing.

```sh
kithraild objective PROJECT "Document the new validation checks" --hold funded
```

Check the device, project, specification hash, draft and mode. The preview should have `applied` set to false and `objective` set to null. Repeat the exact command within two minutes with the returned approval in place of `APPROVAL`. Use `--hold reward` in both commands for reward eligibility.

```sh
kithraild objective PROJECT "Document the new validation checks" --hold funded --approve APPROVAL
kithraild farm status
```

The objective and local hold commit together. Check `applied`, then match the returned objective ID to the hold in `farm status`. On a lost reply, inspect the task board and local holds before retrying. If the CLI or daemon cannot handle this request, upgrade both and repeat the preview. Removing `--hold` would submit ordinary work.

Open **Control center → Local scheduler** to propose a task plan under the hold. Provider work waits for a matching permit through restarts and objective revisions. To end that restriction deliberately, stop any current permit, review the hold and explicitly allow unpaid work. The separate public pickup policy manages its own conditions.

For automatically imported work, [hold new GitHub issues for payment](continuous-work.md#hold-new-github-issues-for-payment) before enabling the feed. Each issue gets a separate hold on the publisher when it enters the queue. Existing issues and review follow-ups keep their terms.

## Check a handoff

Open the objective in the dashboard or run the following commands.

```sh
kithraild status --project PROJECT
kithraild outcome PROJECT OBJECTIVE
kithraild outcome PROJECT OBJECTIVE --after TASK
kithraild status --project PROJECT --focus CANDIDATE
```

The outcome report reopens local evidence. It includes the instruction revision, outstanding work, decisions, failed attempts, current proposal, checks, reviews, available measurements and local allowance holds. Use the returned `next` cursor to request another page. Counts apply to that page. Compare `snapshot` between requests and start over if it changes. An encrypted reference without readable evidence does not establish a passing result.

A verified proposal can still need a publisher. A recorded integration is a separate event. Deployment stays unobserved. Open the original checks and their protected expectations before deciding what to ship.

When a review spans several sections, **Reviews** can show how many included calls are needed. A two-section review with one call left waits. Another project sharing the account can still use that call for a shorter review. The waiting review becomes eligible again when the account can cover it and the other checks pass. Each provider request reserves one call at dispatch. Other work or an interruption can change what remains, so Kithrail checks again before each section and retry. An interrupted assessment starts again with the complete change.

If two tasks produce changes against the same base, both can pass their own checks and still conflict. The report shows **Separate proposals** until the remaining change has been checked on top of the earlier integration. The dashboard also checks the project snapshot before moving between pages. If another device changes the project, start from the first page to review the latest evidence.

A reviewer has a bounded number of opportunities to cite evidence. If the reviewer exhausts those prompts, the device records a local hold for that model and candidate. No vote is issued. The dispatcher can try another eligible model immediately. The hold survives restart. A genuine failed check still blocks the candidate. Interrupted work can reuse its own complete passing reruns for up to 30 minutes while the inputs, reviewer and environment match.

If the complete change cannot fit the reviewer’s context and authorized turns, Kithrail places the same local hold before calling the model. It never asks for a vote on a truncated patch. Another eligible reviewer can take over. To retry with the first reviewer, increase its authorized capacity and release the hold, or submit a smaller change for fresh review. Kithrail never raises the limit automatically. A temporary failure reading a repository does not place a capacity hold.

Open **Reviews** and select the candidate to see why a local reviewer stopped. The device saves a short reason such as a missing reference or copied test output. The hold contains no rejected answer and stays on this device. Older holds can show a generic explanation.

If a device pauses after rejecting a complete answer, the same reviewer resumes with the remaining prompt allowance and a short explanation of what needs fixing. Each section is assessed again. The device keeps no partial vote. An interrupted generation does not count as a completed answer. Account charges and unresolved reservations are tracked separately.

To authorize another attempt after inspecting the issue, use **Retry with …**. The terminal equivalent uses the current `hold` from `review_queue[CANDIDATE].local`.

```sh
kithraild retry-review PROJECT CANDIDATE AGENT --expected HOLD
```

A previous hold cannot authorize a later retry. This removes one local hold. It grants no new provider, account or project authority.

## Offer a guest for an hour

1. [Join the project](operations.md#connect-a-second-device) with a trusted execution grant. If the project requires [independent operators](#assign-independent-operators), your device needs a group that can sign checks. The host needs a compatible isolated guest. Review the authorized project inputs. An administrator of the receiving device can inspect anything delivered there.
2. Select the shared snapshot in environment setup. Wait for all required objects. Stop regular work on this device. A local checkout or a snapshot containing Git metadata cannot be used for this offer.
3. In **Control center → Offer idle compute**, set the minutes and cores. Start with checks only. The optional local review setting uses previously authorized, registered CPU models. Check the paths, disk, transfers, memory, idle threshold and time window in the preview.
4. Confirm the offer. Use **End offer now** to stop. Inspect the last signed results, interrupted job count, worker time and guest transfers on the same panel.

```sh
kithraild volunteer offer PROJECT --minutes 60 --cores 1
kithraild volunteer offer PROJECT --minutes 60 --cores 1 --confirm APPROVAL
kithraild volunteer status
kithraild volunteer end
```

For local reviews add `--review` to both offer commands. Each offer allows one guest for 1 to 1,440 minutes, within the device's CPU limit. It waits for AC power, at least ten minutes of inactivity and the owner's schedule. A return to activity interrupts work. Stop, expiry, restart, pause or a change of approved snapshot or authorization ends the offer. It cannot grant publication, enable a paid provider or enroll the device in other projects. Membership and synchronization persist until changed separately.

## Assign independent operators

For public work, verify who controls each device and who benefits from the result. Only the project owner can sign the grouping. In **Control center → Project permissions** pause the project, withdraw publication authority and reconcile pending operations. Open **Review independence**, group related devices, exclude conflicts, preview the changes and sign. This rotates the project keys and invalidates outstanding approvals. Re-enable publication separately after reviewing the new scope.

```sh
kithraild review-groups PROJECT
kithraild review-groups PROJECT --group LAPTOP,DESKTOP --group BUILDER --group REVIEW_A --group REVIEW_B
```

Repeat the preview command with `--confirm APPROVAL` to apply the exact grouping. A routine public change needs at least four distinct eligible operators across authorship, validation and two approvals. Disagreement, multiple authors and high-risk work may require more. This is an owner attestation. It cannot discover undisclosed common control.

Unassigned devices can help plan. Automatic implementation and answers to task assistance requests wait for an operator assignment because both count as authorship. An excluded operator can author work but cannot validate or review it. **Organization → Local team coverage** reflects these rules. Recommendations count each eligible remote operator once and skip other devices you control when estimating independent review capacity. Adding more local models can improve specialist coverage but cannot supply another operator.

## Verify project copies

Use **Control center → Delivery and recovery → Verify local files** or `kithraild verify-holdings PROJECT`. This authenticates the locally retained objects required by the current view. The next sync carries a signed summary. Check the age and scope of each acknowledgement. A receipt for pause delivery cannot prove the remote process exited. A previous successful read cannot guarantee future storage.

Keep a separate [encrypted backup and recovery key](operations.md#backup-and-recovery). Test recovery before retiring the last intact device. Restored profiles require fresh execution and account enrollment.

## Collect independent evidence

Inspect [model discovery and licensing](models.md) with `kithraild model-trials show PROJECT`. The signed comparisons identify the exact files, benchmark, hardware, sample count and unsafe results. Request independent evaluations before trusting sparse evidence. A signed recommendation alone cannot grant a model download, a license or access to project inputs.

For an optional external reward experiment, see [signed observations](contributions.md#objective-observations). Use an independent test network. The app does not read wallets, send transactions, subscribe to balances or use payment status to rank technical work.
