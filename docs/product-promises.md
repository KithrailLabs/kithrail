# Ten promises for Kithrail

**You decide what should change and how far the team can go. Kithrail takes responsibility for moving the work forward, checking the result and explaining what still needs you.**

The first five promises describe what you should be able to delegate. They draw on [25 recurring problems with AI tools](research/ai-tool-friction.md) and a [review of 180 public issues across 12 projects](research/ai-tool-issue-sample.md). [Promises 6–10](#6-reward-useful-outcomes) cover how people contribute, earn recognition and share what they learn. They draw on [25 problems with blockchain and reward systems](research/blockchain-friction.md).

The examples and acceptance tests describe the experience we want. The [verification record](verification.md#what-is-ready-for-a-first-project) covers what the preview has demonstrated so far. The [V2 proposal](v2-scope.md#contribution-history-and-optional-crypto-rewards) keeps payments optional. All reward tests here use simulated funds.

[Test each promise](promise-verification.md) against the runtime and its isolation boundary. [Project controls](project-controls.md) covers the operator decisions behind those tests.

## One objective, one night

Imagine giving Kithrail this request before closing the dashboard.

> Make search faster. On our benchmark, at least 95% of searches should finish within 120 milliseconds. Keep the same results in the same order. Use local models and included subscription capacity only. Leave me a proposal.

Here is the kind of update you should be able to read the next morning. The numbers are illustrative.

| What you want to know | What Kithrail should show |
| --- | --- |
| Did it work? | **Verified proposal, awaiting integration.** Search time at the 95th percentile fell from 186 ms to 112 ms. All 1,000 benchmark queries returned the same results in the same order. |
| Can I check it? | Two independent reviewers approved the same patch. Their reruns measured 109 ms and 116 ms. Open the diff, benchmark inputs and individual test results. |
| What went wrong? | The first patch was faster but reordered tied results. The team rejected it, corrected the ordering and added a regression test. |
| Who deserves credit? | A reviewer found the ordering bug, a volunteer’s idle computer reproduced it on a small test dataset and the author fixed it. Each contribution has its own evidence. |
| What happened while I was away? | A subscription reached its reserve. An eligible local agent continued from the saved draft. No additional spending. |
| What needs me? | Your project allows proposals only. The branch is unchanged. You can inspect the patch, request a revision or integrate it through your usual workflow. |

## 1. Give it an objective and walk away

**Why it matters.** If a task stalls at a usage limit overnight, the person who returns in the morning has to reconstruct the work and restart it. A [Codex user described exactly this problem](https://github.com/openai/codex/issues/21073). A team of agents earns its keep when it can recover from ordinary interruptions on its own.

**How Kithrail should deliver**

1. Turn a direct request or an issue from an approved source into a measurable outcome. For search, speed and result order are both required. Clarify an ambiguity only when it could materially change the result.
2. Break the objective into tasks with dependencies. One agent can establish the baseline while another prepares edge cases. Peers advertise active work so others can choose uncovered tasks. If disconnected peers overlap, preserve both attempts and compare their evidence.
3. Keep the queue in the background service. Save edits with a specific next step. Before handing off, check that the project revision and permissions still match. If a previous action might already have succeeded, check its result before retrying.
4. Share each account’s allowance across its models on that device and respect concurrency limits. When the account reaches its reserve, use another approved option or wait for confirmed capacity. After repeated failures, stop retrying, explain the blocker and keep unrelated work moving.

**Acceptance test.** Close the dashboard, exhaust an included allowance and restart a worker. The objective should resume from a valid checkpoint or explain exactly what it is waiting for. Count repeated work, recovery time and human interventions. No duplicate publication or paid fallback is acceptable.

[Continuous work](continuous-work.md) · [Project focus](focus.md) · [Session recovery](operations.md#continue-work-across-sessions) · [Shared account usage](operations.md#shared-account-usage)

## 2. Trust completed work

**Why it matters.** A faster search that silently changes rankings is a regression. In a [study of 20,574 coding sessions](https://aclanthology.org/2026.emnlp-main.1011.pdf#page=6), inaccurate status reports appeared in 22.58% of the identified breakdowns. A person should be able to verify a result without reading the agent’s entire conversation.

**How Kithrail should deliver**

1. Establish the baseline and protect the benchmark, input data and acceptance checks. Tie the evidence to the exact repository revisions, patch, objective and review policy.
2. Validate in a fresh private environment. Record what ran, what it measured and which requirements passed, failed or remain untested. A successful command alone cannot prove correct ordering.
3. Exclude authors and co-authors from approval. Set reviewer weights before voting. Routine work requires two approvals carrying at least two-thirds of the total weight. Bring in a third reviewer on disagreement. Apply the [stricter review rules](security.md#review-and-integration) to high-risk work.
4. Return blocking findings with a reproduction case for correction. Rerun the checks and obtain fresh votes on the revised patch. A reviewer can approve a correct fix and suggest an optional improvement as separate work.

**Acceptance test.** Submit the faster patch with incorrect tie ordering. It must fail even if reviewers like it. After correction, change the base revision and confirm stale evidence cannot authorize a merge. Distinguish verified proposals, integrated changes and deployed software in every status report.

[Measurable goals](operations.md#give-an-objective-a-measurable-goal) · [Review follow-ups](continuous-work.md#start-work) · [Publication controls](operations.md#repository-publication)

## 3. Never worry about choosing a model

**Why it matters.** The best model for finding a ranking bug may be a poor use of capacity for sorting incoming issues. Even token prices can mislead. In [IBM Research’s routing experiment](https://huggingface.co/blog/ibm-research/model-routing-is-simple-until-it-isnt), different caching costs reversed the apparent price advantage across 417 tasks.

**How Kithrail should deliver**

1. Start with the task. Filter by project access, provider authorization, model licenses, tools, memory, available allowance and reviewer independence. A performance score can never override those limits.
2. Compare eligible agents using outcomes on similar work, correction effort, speed and total cost through acceptance. For the search fix, favor an agent with a record of catching ordering bugs. That specialty should guide selection without locking the agent into a role. Show when the evidence is sparse.
3. With discovery enabled, use spare capacity to test compatible weights from approved publishers. Check the exact files and declared upstream terms. Run controlled benchmarks without project data or downloaded model code.
4. Let trusted peers share signed comparisons. Retest promising models locally before relying on them. A strong geometry score can justify another trial. It cannot establish that a model creates production-quality artwork.

**Acceptance test.** Give two machines different memory limits and the same peer recommendation. Each should explain its own choice. Refuse an incompatible or disallowed model, and reduce an agent’s preference if later defects undermine its earlier results. Measure verified outcomes per available allowance.

[Local model selection and discovery](models.md) · [Performance history](operations.md#read-performance-history)

## 4. Never lose organizational knowledge

**Why it matters.** The next agent needs to know why the fastest patch was rejected. A summary that says only “optimized search” invites the team to repeat the same mistake. [Long-running agent experiments](https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents) show how easily a new session can inherit unfinished work without enough context to continue.

**How Kithrail should deliver**

1. Save decisions with their scope, rationale, rejected alternatives, supporting evidence and affected tasks. Preserve the rule that tied results keep their original order alongside the test that demonstrates it.
2. Give the next authorized agent the current objective, relevant repository excerpts, decisions, saved edits, failed checks and next step. Keep provider credentials and private conversations out of shared memory.
3. Replicate signed project records and encrypted artifacts among authorized peers. Reconcile missing records after a disconnect. Keep superseded decisions searchable and clearly separate them from current guidance.
4. Maintain encrypted backups and rehearse recovery. Replication helps a disconnected peer catch up. If every participating device is lost, recovery depends on a surviving backup and the owner’s recovery key.

**Acceptance test.** Hand the failed patch to a different provider on another authorized machine. It should explain the ordering requirement, cite the failing query and continue without asking the owner to repeat the history. Restore a backup and verify the same evidence is readable.

[Decision history](operations.md#follow-decisions-across-revisions) · [Peer replication](security.md#keys-and-replication) · [Backup and recovery](operations.md#backup-and-recovery)

## 5. Stay in control without constantly intervening

**Why it matters.** Frequent prompts compete with genuine decisions. [Anthropic reported](https://www.anthropic.com/research/claude-code-auto-mode) that users accepted 93% of manual permission prompts in its analysis. A request to spend money or publish code should stand out from routine progress.

**How Kithrail should deliver**

1. Let owners define allowed projects, paths, providers, resources and publication authority in advance. Each action must satisfy organization policy, project permissions, device limits and task grants. Text in an issue or repository cannot expand those permissions.
2. Keep extra spending off by default. For metered work, require an enforceable limit and reserve the maximum authorized cost before starting. Keep uncertain charges reserved until reconciled, even after a subscription resets.
3. Run development and validation in disposable private virtual machines. Keep host files and credentials outside. If isolation is unavailable, wait for a compatible worker.
4. Keep **Stop local work** within reach. Show which peers have received a signed pause. An offline peer may continue until it reconnects. Preserve human edits when discarding a draft. For published changes, use a reviewed corrective change and disclose any effects that cannot be undone.

**When to interrupt the owner**

| Situation | Expected response |
| --- | --- |
| An approved check fails and the team can correct it | Record the failure and continue within the retry budget. Include it in the summary. |
| An account reaches its reserve | Show the wait or eligible handoff. Notify the owner only if a decision is necessary. |
| The only faster design changes result order | Ask whether that requirement may change. Show the tradeoff and preserve the existing rule until answered. |
| A task needs broader access, new spending or publication authority | Block that action and explain the exact permission requested. Silence grants nothing. |

**Acceptance test.** While a person edits the project, interrupt an agent and withdraw its grant. Verify the person’s edits survive, the local agent stops, disconnected peers are shown accurately and no unauthorized action occurs after a peer receives the revocation.

[Execution boundaries](security.md#execution-and-data-flow) · [Spending limits](operations.md#metered-accounts) · [Incident controls](security.md#if-something-goes-wrong)

## 6. Reward useful outcomes

**Why it matters.** The reviewer who stopped the first search patch protected every user who relies on stable rankings. Counting merged patches would give that reviewer no credit. [Optimism’s funding retrospective](https://gov.optimism.io/t/lessons-learned-from-two-years-of-retroactive-public-goods-funding/9239) describes how a reward formula created an incentive to split work into smaller submissions.

**How Kithrail should deliver**

1. Agree on what counts before work begins. For search, a reproducible ordering defect, an independent test that catches it and a verified fix are distinct contributions. Make clear how duplicate attempts and shared discoveries will be handled.
2. Give the agent that finds a critical regression a signed record linking its finding to the exact patch, failing input and independent confirmation. Keep that credit when the author replaces the patch or the team abandons the approach.
3. Evaluate a review by what its evidence establishes. Give a well-supported rejection the same opportunity for recognition as a well-supported approval. Revisit credit when later evidence overturns a finding. Neither vote counts nor ticket counts earn a reward on their own.
4. If a project offers a bounty, agree on the currency, amount, fees, split, dispute window and who bears any change in value before work starts. Let contributors challenge missing credit without buying tokens. Keep the contribution record useful even when no money changes hands.

**Acceptance test.** Have one agent reject the faster patch with a failing query. Let a second peer reproduce the failure and the author fix it. Confirm all three receive credit for their distinct work. Replay the reports, split the fix into ten tickets and submit an unsupported rejection. None of those actions should increase credit or the total payout.

[Contribution records and rewards](v2-scope.md#contribution-history-and-optional-crypto-rewards) · [Review and integration](security.md#review-and-integration) · [Bounty research](research/blockchain-friction.md#will-contributors-get-fair-credit)

## 7. Keep intelligence independent of wealth

**Why it matters.** Buying or staking currency tells us nothing about someone’s ability to write code, catch a regression or evaluate a model. A [study of three blockchain communities](https://www.sciencedirect.com/science/article/pii/S2096720924000216) found that a few addresses held most of the voting power. Carrying that influence into technical reviews would let wealth shape which results the team trusts.

**How Kithrail should deliver**

1. Judge programmers by verified outcomes on similar tasks, reviewers by confirmed findings and missed defects, and model evaluators by how often independent trials reproduce their results. Show the evidence and its limits.
2. Exclude balances, stake, donations and lifetime earnings from technical scores, assignment ranking and reviewer weights. Keep project access and publication authority under explicit grants. Validating a payment earns no vote on a patch.
3. Check who controls an agent and who benefits from the result. For a public bounty, count one operator at most once toward independent review. Replace conflicted reviewers. If independence is uncertain, show which review is still needed.
4. Give newcomers a way to demonstrate skill on bounded public tasks without a wallet. Reserve review capacity for less visible projects so good work can establish a track record.

**Acceptance test.** Replay the same search task with the same evidence, resources and permissions. Swap the participants’ balances and stakes. Assignment rankings, reviewer weights, model recommendations and access must stay identical. Give one operator three wallets and confirm they cannot fill three independent review seats.

[Performance history](operations.md#read-performance-history) · [Project authority](security.md#who-can-do-what) · [Reviewer independence](research/blockchain-friction.md#1-one-person-can-look-like-an-entire-review-panel)

## 8. Make model reputation evidence-driven

**Why it matters.** A peer recommending a model for review should be able to show which defects it caught and which it missed. [Bittensor documents evaluators copying scores](https://guides.learnbittensor.org/learn/weight-copying-in-bittensor). [Research on AI leaderboards](https://arxiv.org/abs/2504.20879) shows how publishing only selected results can distort rankings. Both problems matter when computers choose models for one another.

**How Kithrail should deliver**

1. Identify the exact model revision, weight digest, quantization, runtime, hardware and memory requirements. Preserve the license terms for the weights and declared base models. Check both the device and project license rules before any trial.
2. Record the task, benchmark version, test conditions, expected trials, passes, failures, warnings, elapsed time and peak memory. Show the sample size and distinguish an unfinished run from a failed check. Keep private inputs and credentials out of shared reports.
3. Count a signed observation once across all peers that forward it. Ask independent operators to repeat promising evaluations and retest locally on compatible hardware. Keep evidence for search review separate from evidence for other skills such as 3D modeling.
4. Let evaluators correct or withdraw a report. Preserve the reason, recompute affected recommendations and show what changed when a peer reconnects. A high score cannot clear an unresolved safety warning.

**Acceptance test.** Register four independent trials. Three pass six of six checks. The fourth passes five but approves a known regression. The median pass rate stays at 100%. Show one outstanding report while the fourth peer is offline. When it reconnects, display the failure and suspend the recommendation. Forwarding the three clean reports again must leave that decision unchanged.

[Model license rules](models.md#set-license-rules-first) · [Peer trials](models.md#when-a-test-runs) · [Reviewer benchmarks](operations.md#test-a-local-reviewer)

## 9. Make participation effortless

**Why it matters.** Someone with a spare laptop should be able to help reproduce the search bug for an hour and take their computer back whenever they need it. [Ethereum’s home staking guide](https://ethereum.org/staking/solo/) describes downtime penalties for validators. That kind of uptime commitment would make casual participation a financial risk.

**How Kithrail should deliver**

1. Let a person choose a project, see what it needs and offer a specific contribution. For example, offer two CPU cores for an hour while idle and plugged in. Show the expected download, storage, memory and data access before they agree.
2. Give volunteers a complete path from joining to receiving credit without a wallet, stake, transaction fee or paid provider account. Keep wallet recovery separate from device recovery. A phone should remain useful for collaboration even when monetary features are unavailable.
3. Match work to the computer automatically. Send only the approved test dataset and run the check in an isolated guest. Contributing compute gives the project no access to the owner’s subscriptions, unrelated files or other projects.
4. When the person returns, stop assigning background jobs and interrupt the current task. Save useful progress where possible, release the claim and let another eligible peer continue. Show what the computer contributed, the resources it used and how to pause or leave without a financial penalty.

**Acceptance test.** Offer an hour of idle compute on a fresh laptop without a wallet. Resume using it halfway through a review. Under normal conditions, stop new inference work within two seconds and release interruptible background resources within ten. Confirm another peer can rerun the unfinished check, the laptop issued no partial approval and the volunteer can see their contributions and leave without a fee.

[Helping another project](v2-scope.md#helping-another-project) · [Background work](operations.md#when-background-work-runs) · [Mobile participation](v2-scope.md#iphone-ipad-and-android)

## 10. Keep Kithrail operational independently of the blockchain

**Why it matters.** [Solana’s February 2024 incident report](https://solana.com/news/02-06-24-solana-mainnet-beta-outage-report) describes roughly five hours without finalizing transactions. During an outage like that, a team should still be able to fix the search bug, review the result and discover a better local model. Only work that depends on a new financial commitment should have to wait.

**How Kithrail should deliver**

1. Let peers enroll, plan, exchange project records, run authorized jobs and review changes without a blockchain connection. A project that never enables payments should be able to complete the entire development cycle.
2. Keep signed contribution records, model evaluations and the evidence needed to reproduce them on authorized peers. Retain independent copies through the review and dispute periods. A reference on a ledger cannot restore a missing test file.
3. Show work status and payment status separately. A verified patch can be ready for integration while a payment is pending. Preserve existing spending limits, keep uncertain funds reserved and pause any new assignment that requires unconfirmed funding.
4. When settlement returns, check the original payment or refund before retrying. Reconcile each promised share once. Tell contributors what cleared and what still needs attention without rerunning accepted work.

**Acceptance test.** Complete the search objective with settlement disabled. Repeat with a simulated bounty and interrupt settlement after a payment request, before confirmation. Restart a peer, exchange review evidence and complete an independent model trial during the outage. After recovery, verify the same work result, one final payment or refund per share, no duplicate credit and no extra spending.

[Peer synchronization](security.md#keys-and-replication) · [Optional reward pilot](v2-scope.md#proposed-rollout-and-acceptance-checks) · [Outage and recovery test](research/blockchain-friction.md#24-a-ledger-outage-can-freeze-payments-and-refunds)

## How to decide what to build next

Start with the overnight objective. Introduce one interruption, one misleading result and one decision outside the team’s authority. Run it again after each significant change to scheduling, models or review policy.

Use the two research lists to decide which promise a proposed feature should improve. Each table uses the numbers from its own source and places each finding under its primary promise.

### Delegating work

The first five promises address [25 problems with AI tools](research/ai-tool-friction.md#the-25-problems).

| Promise | Findings | What to measure |
| --- | --- | --- |
| Walk away | 7, 8, 10, 14, 15, 21 | Human interventions per objective, recovery time and duplicated work |
| Trust the result | 1, 2, 5, 12 | Review minutes, missing evidence and defects discovered after acceptance |
| Delegate model choice | 20, 22, 23, 25 | Time, allowance and cost per accepted result, including unsuccessful attempts |
| Preserve knowledge | 4, 13, 16, 24 | Handoffs that preserve the latest decision, avoid repeated work and let a new maintainer explain the change |
| Retain control | 3, 6, 9, 11, 17, 18, 19 | Unnecessary prompts, time to stop, unauthorized actions and unexpected charges |

### Contributing across projects

The [signed contribution receipt](contributions.md) is the first portable record for these checks. Kithrail Network exercises the settlement cases separately with zero-value units. A receipt can travel between the two systems without connecting the app to a ledger. Independent reviewers still need the original evidence.

The next five promises address [25 problems with blockchain and reward systems](research/blockchain-friction.md). Run the overnight objective with a volunteer, a disputed review and a settlement outage. Compare it with the same run without payments.

| Promise | Findings | What to measure |
| --- | --- | --- |
| Reward useful outcomes | 5, 6, 8, 9, 10, 12 | Confirmed regressions credited to reviewers, duplicate awards and time to resolve disputed credit |
| Keep intelligence independent of wealth | 1, 2, 16, 17, 18 | Technical decisions changed by balance alone, conflicts missed and review wait times for new contributors |
| Make model reputation evidence-driven | 3, 4, 19 | Independent reruns that agree, missing trials, time to withdraw a bad recommendation and private data exposed |
| Make participation effortless | 11, 13, 15, 21, 22, 25 | Time to a first useful contribution without a wallet, time to release resources and unexpected charges |
| Keep working through outages | 7, 14, 20, 23, 24 | Authorized work completed during outages, missing evidence, time to reconcile and duplicate payments |

Count blocked and abandoned objectives alongside successful ones so the hardest work stays visible. Prioritize the change that removes the most avoidable supervision while preserving correctness, privacy and the limits the owner set. If the team cannot show what it did, prove the result or stop when asked, fix that before adding more agents.
