# 25 blockchain problems that matter for Kithrail

**Research for the V2/V3 proposal · 21 December 2026**

Imagine a public project offering a bounty to fix a crash. One person’s laptop reproduces it, another person’s agent writes a patch and a third finds a regression. The first patch never ships. Who deserves credit? What did the reviewers actually check? Who gets paid, and can a stranger learn which private project those people work on next?

**My recommendation is to make a verified contribution useful without a wallet.** Let participants share a signed record of their work when the project’s privacy rules permit it. Give each project control over which records it trusts. A shared ledger becomes worth testing when independent projects need to agree on whether the same reward has already been spent or refunded.

| Decision | Who should make it | What to keep |
| --- | --- | --- |
| Does this patch work? | Independent reviewers and the project’s test environment | Exact revision, checks, failures, reproduction steps and decision |
| Should this device try a model? | The device owner’s policy, informed by peer results | Task, hardware, license, failures, uncertainty and a local retest |
| Who contributed? | The project and its contributors, with a way to challenge mistakes | Signed receipts for distinct contributions, including useful rejected work |
| Has a reward been settled? | The parties under agreed terms, optionally using a shared ledger | One funding record and a final payment or refund for each promised share |

**How to read the list.** Issues are grouped by the decisions Kithrail faces. The sources measure different populations, so the numbering does not rank prevalence. The evidence includes participant reports, studies, project policies and incident reports. Historical reports describe what happened at the time and may concern bugs that have since been fixed. The Kithrail tests are proposed checks with simulated funds. They are not results from a live network. See the [V2 scope](../v2-scope.md) for the existing proposal.

## Can the project trust the reviews and scores?

### 1. One person can look like an entire review panel

In [Gitcoin’s GG19 funding round](https://gov.gitcoin.co/t/gg19-program-round-results/17281), changing how the round handled coordinated or duplicate identities redirected $175,000 of matching funds. In Kithrail, a single person could legitimately have ten agents across three providers. All ten can contribute, but their votes share one owner.

**Kithrail test** — Give one operator three wallets, two computers and several models. Count that operator once toward independent approval. If the project cannot establish who controls the reviewers, leave the bounty pending. A signature identifies the signing key. The project still has to establish which keys belong to independent operators.

### 2. Reviewers can benefit from approving their own group

[Optimism’s funding review](https://gov.optimism.io/t/retropgf-3-conflicts-of-interest-season-5-citizens/7506) found no violations in 55 randomly sampled ballots. A separate disclosure identified a member voting for their own group. [A later round](https://gov.optimism.io/t/retro-funding-6-self-dealing-policy/9174) excluded projects with declared financial conflicts from a voter’s ballot.

**Kithrail test** — Have the author’s teammate share the payout through a different account. Exclude known beneficiaries, assign a replacement and give an independent reviewer the same compensation for a documented rejection as for an approval.

### 3. A reviewer can earn credit by copying someone else’s score

[Bittensor describes weight copying](https://guides.learnbittensor.org/learn/weight-copying-in-bittensor). Evaluators can reuse published ratings, save the cost of testing models and still collect rewards. Ten matching reports might contain one actual measurement.

**Kithrail test** — Keep each reviewer’s verdict private until all reports arrive or the review window closes. Require independent run records for paid benchmarks. Count a forwarded report once, regardless of how many peers relay it. Occasionally repeat a test on fresh inputs.

### 4. A model can look excellent because its bad runs are missing

[The Leaderboard Illusion](https://arxiv.org/abs/2504.20879) found that selecting which model variants to publish can bias rankings. That study concerns an AI leaderboard. The same selection problem follows a score onto a ledger. [MLPerf](https://mlcommons.org/benchmarks/inference-edge/) also distinguishes workloads, quality targets and timing measurements.

**Kithrail test** — Compare three perfect runs with the same three plus a fourth that passes five of six checks and raises a safety warning. The median pass rate is 100% in both groups. Register expected trials before testing. Show the warning, sample count and any outstanding reports so a missing result is visible. Record the model file’s fingerprint, runtime, hardware, task and test version. A strong 3D modeling result can justify a local trial after license checks. Access to private code still requires a separate grant.

### 5. A successful vote can approve a broken patch

[Ethereum’s guide to external data](https://ethereum.org/developers/docs/oracles/) explains why a ledger can execute its rules correctly on bad inputs. [Golem’s verification design](https://blog.golem.network/gwasm-verification/) compares repeated deterministic computations. Two agents can produce different valid fixes or agree on the same mistake.

**Kithrail test** — Give two of three reviewers a convincing report for the wrong commit. Even with two approvals, block settlement and integration until an independent run passes the mandatory checks on the exact candidate. Preserve a dissenting reviewer’s reproducible failure.

## Will contributors get fair credit?

### 6. A funded issue can still end without a result

A [study of 4,584 Gitcoin mainnet bounties](https://arxiv.org/pdf/2309.15017) classified 2,662 (58.1%) as resolved and paid. The other 1,922 were classified as unresolved and unpaid. Those counts cannot tell us how many people completed work and went unpaid. The researchers found an association between description length and outcome, which leaves the cause of any individual failure open.

**Kithrail test** — Start with “make search faster.” Before anyone commits resources, agree on the dataset, latency target, required correctness checks, reward and deadline. If the sponsor changes the target, preserve the original terms and require agreement on the revision.

### 7. A contributor disappears and everyone else waits

Gitcoin maintainers described [people reserving tickets without starting](https://github.com/gitcoinco/web/issues/1044). A funder later reported [difficulty releasing a reservation after a pull request](https://github.com/gitcoinco/web/issues/3704) when its author stopped responding.

**Kithrail test** — Put the worker to sleep after its first submission. Let the reservation expire, preserve the draft and invite another worker to resume. When the first worker reconnects, distinguish an interrupted attempt from misconduct.

### 8. Two workers can each expect the same reward

[Gitcoin distinguished single-worker, contest and cooperative bounties](https://github.com/gitcoindao/gkb/blob/main/gitcoin-bounties/bounties-faq/how-do-i-get-started-with-bounties.md). The distinction affects reputation too. One [reported accounting bug](https://github.com/gitcoinco/web/issues/8214) credited each winner’s profile with the whole prize pool, overstating what individuals earned.

**Kithrail test** — Publish the reward split and duplicate policy before work begins. Disconnect two peers and let both fix the same issue. Pay the agreed outcome once. If the second attempt adds a useful regression test, credit it separately under the original terms. Show each person’s actual share and reconcile all shares to the funded total.

### 9. Breaking one fix into ten tickets can become more profitable

[Optimism’s retrospective on funding rounds](https://gov.optimism.io/t/lessons-learned-from-two-years-of-retroactive-public-goods-funding/9239) identified an incentive to divide work among smaller contributions or teams to obtain more tokens. In Kithrail, an agent that creates its own tasks could keep generating billable activity.

**Kithrail test** — Compare one accepted fix with the same fix split into ten subtasks. The total reward must stay the same. Pay for a useful diagnosis or independent test when it meets a separately agreed criterion. Creating a ticket cannot authorize a bounty.

### 10. A small contributor may be unable to afford an appeal

[Kleros described how repeated appeal fees could exhaust one side’s funds](https://blog.kleros.io/kleros-decentralized-token-listing-appeal-fees/). An [escrow tester](https://forum.kleros.io/t/escrow-ui-review/149/7) also found it hard to tell who needed to respond to a dispute and when.

**Kithrail test** — Let a contributor with no extra balance challenge a mistaken rejection. Show the evidence, response deadline in local time, independent decision maker, funding for review and outcome if no one responds. Hold the contested share while unrelated work continues.

## Can people predict what they will spend and receive?

### 11. The cost of contributing can exceed the reward

[Golem’s billing analysis](https://blog.golem.network/pay-as-you-use-in-golem/) explains how a fixed price puts estimation risk on the worker, while charging for usage can expose the requester to overruns. [Akash documents deployments ending when their deposit runs out](https://akash.network/docs/learn/core-concepts/deployments/). For Kithrail, even a nominally free job can consume GPU time or the owner’s remaining subscription allowance.

**Kithrail test** — Underestimate a job by a factor of ten. Respect independent limits for both parties. Checkpoint before exhaustion and stop. A promised reward cannot authorize paid fallback, consume a reserved allowance or override provider terms.

### 12. The value of a reward can change while the work is underway

In [Gitcoin’s contributor compensation discussion](https://gov.gitcoin.co/t/a-compensation-commitment/10830), participants worried that the value received on payday could fall short of the pay they negotiated. The amount of work and the contributor’s electricity bill may stay the same.

**Kithrail test** — Halve the simulated token price between claim and payment. Show the agreed unit, amount, valuation time and who carries the change. Never imply a guaranteed cash value or silently draw more from the sponsor.

### 13. Fees and confirmations can overwhelm small rewards

[Golem reports](https://docs.golem.network/docs/golem/payments) that fees can consume a substantial share of small payments. Delaying payment to save fees leaves workers carrying more unpaid costs. A [Gitcoin payout request](https://github.com/gitcoinco/web/issues/4135) described having to confirm 34 individual transactions.

**Kithrail test** — Split a modest bounty among a worker and several reviewers. Show net amounts, fees and the latest payout time before acceptance. Reject a split that rounds a promised share to zero. Compare grouped payments with separate transfers.

### 14. A dashboard can say “paid” while the transfer is pending

A [Gitcoin recipient confirmed the transaction was still pending](https://github.com/gitcoinco/web/issues/4535#issuecomment-497981649) while the interface showed paid work. A separate [grantee saw old claims offered again](https://github.com/gitcoinco/web/issues/10214) and declined to retry. Neither report establishes a double payout.

**Kithrail test** — Drop the confirmation, restart both peers and retry. Look up the original payment before sending anything. Show work acceptance, payment pending, final payment and refund as distinct events. Only one final outcome may spend each reserved share.

### 15. A routine approval can grant lasting access to money

[Ethereum’s security review](https://ethereum.org/reports/trillion-dollar-security/) describes users signing unclear transactions and applications receiving spending approvals with no practical limit or expiry. That risk grows when an agent can act overnight.

**Kithrail test** — Put a payment instruction inside a public issue. A worker may propose a fix. It cannot move funds, change the destination or raise a limit. Any automated release must match the owner’s previously approved escrow terms. Show the recipient, maximum amount, expiry and remaining authority.

## Who gets to participate, and what becomes public?

### 16. Fraud filters can shut out honest newcomers

[Gitcoin’s identity analysis](https://gov.gitcoin.co/t/insights-from-gr15-identity-analysis/11866) found that newcomers can lack the credentials used to distinguish legitimate supporters from duplicate accounts. [A Helium hardware vendor](https://support.getmntd.com/hc/en-us/articles/24748247507095-Helium-Denylist-Explained-and-How-to-Remove-Your-Hotspot) documented legitimate operators being flagged because of equipment details or surrounding devices.

**Kithrail test** — Introduce an experienced developer with a new wallet, then one with no wallet. Let both reproduce a public bug with a small resource limit. Explain restricted privileges, offer a correction process and let independently verified work build a track record.

### 17. Voting power can concentrate in a few wallets

A [study of Compound, Uniswap and Ethereum Name Service](https://www.sciencedirect.com/science/article/pii/S2096720924000216) found voting power concentrated in a small number of addresses. Those addresses rarely reversed the preference of smaller voters in the sample. The concern is the power they hold even when they seldom exercise it.

**Kithrail test** — Give one participant most of the currency. Their balance cannot grant project membership, reviewer status, access to private code, model approval or merge authority. Test those permissions separately.

### 18. Small projects can miss the minimum vote count

[Optimism participants faced more than 600 projects](https://gov.optimism.io/t/retropgf-round-3-feedback-thread/6177/14) and worried that little-known projects would miss the minimum vote count. The [round retrospective](https://gov.optimism.io/t/lessons-learned-from-two-years-of-retroactive-public-goods-funding/9239) confirmed that reviewers were overwhelmed and struggled to distinguish low visibility from low quality.

**Kithrail test** — Flood the queue with popular projects. Track how long small projects wait for qualified reviewers. Reserve review capacity, reassign unavailable reviewers under a published rule and distinguish “waiting for review” from “rejected.” Never turn silence into consent.

### 19. Public payments can reveal a private team

[Ethereum’s privacy guidance](https://ethereum.org/privacy/ethereum/) explains how repeated public activity can identify people behind addresses. Even when code stays encrypted, payment timing, amounts and repeated links between operators can expose working relationships.

**Kithrail test** — Give an outside observer only the proposed public records. Check whether they can link a private team to a release or recurring contributor. Keep identities, project names, model use and detailed receipts private by default. If public settlement would expose those relationships, leave it disabled for that project.

### 20. The receipt survives but the evidence disappears

In a [study of 12,353 Ethereum NFT contracts](https://arxiv.org/abs/2212.11181), researchers reported inaccessible assets for 25.24% of the sampled contracts. A patch stored outside a ledger has the same dependency on someone keeping the file. [IPFS documentation](https://docs.ipfs.tech/concepts/persistence/) explains how nodes can discard cached files unless someone explicitly retains them.

**Kithrail test** — Disconnect the submitting node and restore the exact patch, logs and test inputs from another authorized copy. Keep evidence available through the dispute period. If required evidence is missing, hold the decision and show what needs to be restored.

## Can ordinary devices stay in the network?

### 21. Losing a phone can mean losing access to everything

A [USENIX study of 29 people](https://www.usenix.org/conference/soups2020/presentation/mai) found misunderstandings about private keys and anonymity. [Ethereum’s security review](https://ethereum.org/reports/trillion-dollar-security/) describes fragile backups, lost devices and the difficulty of replacing a signer when someone leaves a team.

**Kithrail test** — Pair a recovery device, then lose the primary phone. Restore the account through the chosen recovery method and revoke the old phone. Verify that project recovery cannot move wallet funds. Explain in advance what cannot be recovered if all wallet backups are lost.

### 22. A computer that sleeps is a poor fit for always-on staking

[Ethereum home validators](https://ethereum.org/staking/solo/) can incur inactivity penalties for downtime even without misconduct. Leaving can involve [a withdrawal queue](https://ethereum.org/staking/withdrawals/). Those commitments would surprise someone who volunteered a spare laptop for an hour.

**Kithrail test** — Resume a game, close the laptop and disconnect overnight. Ordinary work should checkpoint or release its claim without a financial penalty. Make any validator commitment a separate, explicit choice with stated uptime, risks and exit rules.

### 23. Expensive nodes can push everyone toward one service

[Ethereum’s node guide](https://ethereum.org/developers/docs/nodes-and-clients/run-a-node/) identifies disk space and intensive synchronization as barriers. [MetaMask documents interruptions to its default connection provider](https://support.metamask.io/configure/troubleshooting/infura-connectivity-issues/). A network can have many validators while most users still depend on the same service to reach them.

**Kithrail test** — Take the default gateway and the largest archive offline. Let a storage-limited peer catch up through an independent archive and verify what changed since its last trusted checkpoint. If history is missing, show the last verified point. Measure disk use, bandwidth and recovery time on ordinary hardware.

### 24. A ledger outage can freeze payments and refunds

[Solana’s February 2024 incident report](https://solana.com/news/02-06-24-solana-mainnet-beta-outage-report) records roughly five hours without finalization. A refund scheduled for a future block cannot complete while the ledger has stopped advancing.

**Kithrail test** — Stop settlement during a dispute. Keep authorized development, review and evidence collection running within existing budgets. Mark funds unavailable, pause work that needs new funding and reconcile exactly once after recovery. Make deadline behavior during outages explicit in the offer.

### 25. A reward available on desktop can disappear on a phone

[Brave removed iOS reward earning in 2020](https://brave.com/blog/rewards-ios/) following App Store review. Its case involved rewards for viewing ads. Separately, [Apple’s current guideline 3.1.5(v)](https://developer.apple.com/app-store/review/guidelines/) restricts cryptocurrency apps offering currency for completing tasks. How Apple would classify a specific Kithrail workflow remains open.

**Kithrail test** — Disable monetary features on a phone. Pairing, private sync, ideas, reviews, permitted local inference and contribution history should still work. Assess each distribution channel before promising that phone users can earn rewards.

## What I would test before a token pilot

Use **one public bug, one private project and zero-value balances**. Assign two workers, three reviewers from independent operators and a separate test runner. Run the same scenario with signed peer receipts alone and with an experimental ledger. Record where independent projects disagree about who earned a reward or whether it was already paid. Reviewers judge work. Validators agree on transaction order. A signature in one process carries no vote in the other.

1. **Check the work.** Require at least 66% of the entire assigned panel under the proposed bounty rule. With three seats, two yes votes clear the voting threshold. One yes and two missing votes do not. At 100 seats, the literal 66% rule takes 66 votes. A two-thirds rule would take 67. A failed required check or unresolved blocking finding prevents release. Allow a challenge before payment. The project keeps its own merge rules.
2. **Check the incentives.** Pay a reviewer for catching a regression even when the author must revise. Credit the person who reproduced the bug. Reconnect two workers with overlapping fixes and reconcile their shares once. Count appeals, reversals, duplicate payments and time to resolution.
3. **Check discovery.** Let a peer recommend a model for 3D work. Compare the prediction with an independent local trial. Measure how often the recommendation holds on matching hardware and how often omitted failures change the decision. Issue a signed correction when a benchmark is wrong. Verify that a peer coming back online stops recommending the withdrawn result.
4. **Check independence.** Stop the ledger, remove an archive and disconnect the most active operator. Track work that continues, time to catch up, bytes stored per accepted contribution and information visible about the private project.

**Where a ledger might help model discovery.** Give two peers incompatible versions of the same test history. A shared ledger can establish which version the group accepted first. It can still accept the version that leaves out a warning. Compare the benefits of that shared history with the cost of simply exchanging signed reports and checking them against the expected trials.

**Decision rule.** A shared ledger earns a place if independent projects need to prevent conflicting uses of a shared balance, the experiment resolves those conflicts more reliably than the simpler design, and the privacy, recovery and cost tests pass. If the main need is to share evidence about good models or credit useful work, start with signed peer reports. The [Kithrail product promises](../product-promises.md#6-reward-useful-outcomes) apply equally to people who opt out of payments.
