# Continuous work on Kithrail

Give the team an outcome in the dashboard or mark a public GitHub issue for the team. The publisher brings selected reports into the same signed queue that holds your requests. Any eligible machine can then plan, implement or review. With publication enabled, the team can move on to the next change from the newly accepted revision.

For a first mixed team, [try the paused coding example](getting-started.md#try-providers-together-before-opening-a-repository). It needs no checkout or Git credentials. You can check provider assignments and validation on the built-in exercise before sending any project code.

## Connect the checkout once

For wallet-free work choose **No, continue without rewards** on first launch. Use one project for a given branch. When you add another computer, [join that project](operations.md#connect-a-second-device) so the machines share one history, one queue and one publication policy.

1. Open **Projects → Create project → Import ProjectSpec → Kithrail source**. Choose the narrowest scope that covers the work. The table below lists the two general development options. The smaller [test and scheduler exercises](operations.md#use-kithrail-on-its-own-source) also work for a first run.
2. Choose a local checkout of the public repository. Review **Provider permissions** and **Project model licenses**. Preview the commit and file access, then choose **Connect project**. Uncommitted edits stay outside the project. The initial mode is proposals only.
3. Both development scopes exceed the default guest limits. Check **Projects → Environment** on each trusted build device. For a shortfall, choose **Review guest limits**. Compare **Guest and model limits** with the table below and the host ceilings. If the owner approves, adjust the limits and choose **Save limits**. These settings affect every project on this device.
4. Review existing assignments, [active agents per provider](operations.md#active-agents-per-provider) and [project focus](focus.md) before enabling contributions. Other projects can resume provider calls and publication under existing grants. Reopen **Projects → Set up environment**. On a compatible trusted device, select **Run required candidate checks on this computer**, confirm device-wide contributions if prompted and choose **Save environment**. The checkbox stays hidden while guest requirements are unmet.
5. Use **Prepare Rust dependencies** to review the selected lockfile and approve a bounded download on each build node. The guest compiles offline. Run a baseline with the pinned inputs and resolve failed checks before assigning models. For another device, share a scoped snapshot or connect an equivalent committed checkout.

   If a pinned `Cargo.lock` or package selection changes, that computer holds affected work before booting the guest. This preserves the task’s retry budget. In **Projects → Manage dependencies**, review the new selection and refresh the registry. Cached packages can be reused. Approve any additional downloads separately. You can remove the registry if no workspace packages are required. Other projects and prepared peers can keep working.
6. In **Workforce**, use [Find models for my team](models.md#find-models-for-my-team) for local workers. Optionally connect [authorized providers](operations.md#authorized-providers) and confirm which models can contribute to the project. Open **Setup guide** to check coverage, validation and allowances.

| Scope | Eligible changes | Required check | Minimum per guest |
| --- | --- | --- | --- |
| **Develop Kithrail** | Scheduling, focus, source search, symbol matching, editing context, avatars and related tests | Six Rust crates | 2 cores, 2 GiB RAM, 2 GiB disk, 192 MiB transfers, 20 minutes |
| **Develop runtime** | The smaller scope plus planning, work allocation, agent coordination, role coverage and runtime tests | The entire approved Rust workspace for this preset, including the runtime, fleet and scheduler crates | 2 cores, 3 GiB RAM, 6 GiB disk, 512 MiB transfers, 40 minutes |

If **Setup guide** shows **Prepare Rust dependencies**, open it to review the selected lockfile and package checksums. **Projects → Local baseline** opens the same review when required dependencies are missing. An empty-cache run of **Develop runtime** downloaded about 136 MiB. The initial limit is 128 MiB. For that runtime package selection, you can choose the suggested 256 MiB limit or enter your own. Review the amount and confirm before choosing **Prepare registry**. Fully cached installations use a zero download allowance and still require confirmation. Return to **Projects** to run the baseline.

The larger scope needs the guest's OpenSSL development libraries. Both scopes use Rust 1.99.1, Python 3.12.16 and an embedded verification script. Cargo verifies the reduced dependency set against the approved lockfile. The exact writable paths are visible before enrollment. Manifests, isolation, credentials, billing, publisher code and the verifier remain read-only. Adding a writable path requires a new review of project access.

Both presets include an independent scheduling test in the signed project specification. The guest checks fresh priorities, critical work, aging and step order through the scheduler’s public API before running the workspace tests. Look for **Verified scheduler priority contract** in the check report. Both stages must pass, even if a patch replaces the scheduler’s own tests. Existing projects keep their previously approved checks. Review the updated preset and run a new baseline to adopt this check.

Both presets include `crates/windows` as a protected input. Cargo reads platform-specific dependency manifests even when the guest runs Linux. The native Windows jobs exercise that platform's implementation. For a checkout that predates the Windows crate, use the matching older project specification or select a newer commit and review the updated inputs before running a new baseline.

## Start work

**Direct request.** In **Projects → Continuous work**, select **New request**. Describe the outcome and how you would verify it. For example, “In the scheduler, preserve priority for critical fixes when a second project becomes busy. Cover the change with a regression test.” Use **Submit and add another** to build a backlog. Direct requests work with all optional sources off.

For a small edit, identify the writable file and describe the exact change. For example, “Replace east with west in routes.txt. Keep the entry on one line.” Kithrail can keep a short, routine request like this in one task with its acceptance criteria. Project checks and independent review still apply. Use separate requests when you want separately reviewed proposals.

**GitHub issues.** On the designated publisher, choose **Choose sources**, select the public repository and decide which reports should enter the queue. Use **Preview sources** to review the repository identity and the first page, then **Enable continuous work**.

| Selection | Who can introduce work |
| --- | --- |
| Only issues labelled `kithrail` | People who can apply that label. This is the default. |
| Owners, members and collaborators | Issue authors reported in one of those GitHub associations. |
| All eligible public issues | Anyone able to file an issue. This can use your authorized compute and provider allowances. |

The publisher reads the [public GitHub issues API](https://docs.github.com/en/rest/issues/issues#list-repository-issues) without provider or Git credentials. It checks the repository ID, scans one page of up to 20 open entries per project at most once every 15 minutes in the background and observes GitHub backoff. **Check now** requests an earlier scan. Pull requests, locked reports, malformed input and reserved operations are excluded. Reports need a plain title of at most 512 bytes and a body of at most 8,192 bytes. An inspection contacts GitHub even with peer networking off. Leave the issue source off to avoid polling GitHub. The original title and description travel together. Planners can use the description as context. If the planner is unavailable, the built-in rules use the headline for one task so logs and reproduction steps do not become separate assignments.

On a busy publisher the least recently checked project goes first. Each 15-second turn starts at most one public scan. A scan uses two requests, a source preview uses three and enabling the preview uses one. The publisher records each attempt before connecting, including a call that later times out. All projects on that device share a rolling limit of 60 requests per hour. Other clients using the same public address can consume the [GitHub allowance](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api). Continuous work shows the current allowance and earliest retry. **Check now** observes the same limit and [GitHub retry guidance](https://docs.github.com/en/rest/using-the-rest-api/best-practices-for-using-the-rest-api). A restart preserves the wait. Direct requests and approved review follow-ups continue during the wait.

**Review follow-ups.** Enable this source on its own or alongside issues. An independent reviewer can approve a correct routine change and suggest a separate improvement with a concrete verification criterion. After every task in the objective has been accepted, at most one suggestion per accepted change becomes a new lower-priority request. The reviewer’s suggested change becomes the task and its verification instruction becomes a required acceptance criterion. Kithrail reuses the original task’s domain and resource requirements without another planning call. Follow-ups cannot generate another chain. A defect that affects correctness still blocks acceptance and goes back for correction.

Kithrail skips common English declines such as “No further changes are needed” when looking for new work. This leaves the slot open for another reviewer’s suggestion and preserves the original vote. The filter cannot recognize every way to decline or assess how useful a suggested task will be.

On the first assessment of a section, a reviewer with permission can propose a follow-up. If the evidence fails a check, the retry asks only for the assessment, a citation and independent evidence. This keeps the remaining turn available for the review. Every approval still needs valid evidence. An invalid answer can leave the task waiting for a different reviewer.

### Hold new GitHub issues for payment

By default, new issues use ordinary project permissions. On the publisher, open **Projects → Continuous work → Choose sources** or **Edit sources**. Select a public repository. Under **New issue work on this publisher**, choose **Wait for a KITH reward permit** for independently assessed contributions or **Wait for external funding** for work with agreed funding. Choose **Preview sources**, then **Review issue holds…**. Check the GitHub repository ID, issue selection, open limit, publisher and terms in the system dialog. This extra confirmation repeats the three-request source preview before enabling the feed.

**Only this publisher waits.** Each new issue and its local hold are saved together before a provider can start here. Authorized peers see the issue and keep their own permissions. Arrange their terms separately if every device must wait. Direct requests, existing issues, independent checks and review follow-ups keep their existing rules. Creating the hold requires no wallet and grants no spending authority. It guarantees no payment.

On a headless publisher, inspect the feed first. Verify `project`, `device`, `spec`, the prior `revision`, `scope` and `issue_hold`. Replace `SOURCE_PREVIEW` with its `approval` value and repeat the same options. For project funding use `--hold funded` in **both** commands. Omit `--follow-ups` in both if you only want issues.

```sh
kithraild intake inspect "$PROJECT" --repository kithrail --hold reward --follow-ups --limit 3
kithraild intake enable "$PROJECT" --repository kithrail --hold reward --follow-ups --limit 3 --approval "$SOURCE_PREVIEW"
kithraild intake status "$PROJECT"
kithraild farm status
```

Confirm `cursor.issue_hold` matches your selection. Once contributions are enabled and the project is running, each imported issue occupies an open slot. Open **Control center → Local scheduler** for the matching objective, plan it under the hold and review the required permit. Stopping or replacing the feed leaves existing holds in place across restarts. Only authorize unpaid work if you explicitly wish to end that restriction.

If the reply is lost, check both status commands before retrying. When consent is missing or stale, inspect and confirm the source again on the current publisher. A daemon that only understands ordinary intake cannot poll a held feed with its existing grant. Upgrade the daemon and client together if they cannot confirm the terms. Dropping `--hold` and approving a new feed allows future issues to run unpaid.

### Why an issue did not appear

On the publisher, open **Continuous work** to see the latest page or **Preview sources** to inspect the first page. Look under **skipped**. Kithrail shows issue numbers only for selected reports with a verified repository link that need an edit or a direct instruction. Shorten an oversized report to a 512-byte title and 8,192-byte body, or replace unclear or hidden formatting with a plain title and description. Reserved operations need a separate authorized request. Editing an issue cannot grant access.

Other exclusions show counts only. Pull requests, locked or closed items, reports outside your selection, unverified references and duplicates do not enter the queue. Reports waiting for space are separate. A later scan can pick up a corrected report when that page returns and a slot is free. Editing an already imported issue does not revise the existing objective. Use **Revise** in Kithrail for that.

The publisher keeps at most one page of 20 local diagnostic entries. Starting a fresh scan clears the previous reasons. Disabling intake removes its local cursor. Rejected titles, bodies and author details never enter the diagnostic record or the shared project history.

## Let agents suggest the next improvement

For an included provider, open **Workforce → Connect provider**, review the account and model selection, then check **Allow selected models to propose improvements when this project is idle**. Each suggestion uses the same shared subscription allowance. The switch starts off. Assigning those models again with the switch off removes their permission to suggest work on this project. It leaves their other projects and other models unchanged. A metered assignment cannot use this switch.

Even a hosted agent needs a working private guest on the contributing computer to suggest work. Review **Check setup → Installation checks** and the device’s [background work limits](operations.md#when-background-work-runs). By default, an interactive computer waits for AC power and ten minutes without input.

Enable **Allow this model to propose improvements when idle** in the project's local setup, or grant that permission to a team. The normal limit is one accepted suggestion for the current vision and human direction. A reviewer voting for an agent's work does not replenish that allowance.

For ongoing maintenance, the project owner can open **Projects → Idle maintenance → Allow more suggestions**. Choose a limit of 1–8 extra suggestions, a duration of 1–168 hours and a cooldown of 1–24 hours. Choose **Review limits**, then **Sign these limits**. For example, two extra suggestions in 48 hours with a six-hour cooldown can keep a small team working over a weekend.

Each extra suggestion needs a new, routine issue supported by a project reference. Kithrail waits until the previous improvement has passed independent review and every task has a recorded adoption or integration. It also waits for the cooldown after delivery and an idle project queue. A cancelled task, unresolved review or unadopted patch cannot start the next improvement. Agents can return no suggestion. A computer that finishes a pass waits for another opportunity instead of repeatedly asking the same question.

Extra suggestions can use local models or approved included usage. The project owner cannot enable a model on someone else's computer. Other agents can pick up a new objective automatically under their existing grants and budgets. If work must remain entirely free, limit every worker to local or included usage before enabling this.

Use **Stop extra suggestions** to end this grant. Existing work and the ordinary one-suggestion limit remain in place. Remove the discovery permission in local setup to stop suggestions on one computer, or pause the project to stop dispatch. Disconnected peers receive a signed stop when they reconnect. The duration continues while offline or paused. A new human direction, an explicit project edit or a change in membership policy ends the extra allowance. The grant never renews automatically.

On the owner's headless node, review the scope and copy its `approval` value before enabling it.

If a subscription call was sent but no reply arrived, **Projects → Idle maintenance** shows **Check subscription call**. Open the linked **Account history** and match the reservation against the provider's usage before confirming any charge. On a headless node, `kithraild maintenance status "$PROJECT"` shows the local account and reservation under `subscription_hold`. Switching models on the same account or restarting the computer cannot repeat that request.

An authorized local model or another account can still suggest work if the guest, device and allowance checks pass. The warning clears from this panel while another worker is checking the project or once the opportunity changes. The original call stays reserved in Account history until reconciled. The account and reservation stay on this computer.

If this computer already checked the current opportunity, **Idle maintenance** and `maintenance status` show why it stopped. The result distinguishes no useful gap, a malformed response, missing evidence, an unsupported citation, a risk outside the project’s grant and a rejected suggestion. This explanation stays on the device.

After a malformed reply, missing evidence or an unsupported citation from a free local worker, **Maintenance** shows when one other local model can try. The second model must have different weights and existing project permission. The daemon checks inactivity, live permissions and capacity again. It records use of this extra turn before generation, so restarting cannot repeat it. The rejected text stays out of the next prompt. This cannot call a subscription or metered provider or increase the signed suggestion limit.

A clean finding that no work is needed, a risk outside the grant or a project rejection ends the attempt. Another authorized peer can still make its own assessment.

If an interrupted database write prevents saving a proposal, Kithrail checks that the original agent still has permission for that opportunity. It can retry the same write once without asking the model to generate again. If the second write fails and the computer can still save a local receipt, **Maintenance** marks the pass interrupted. Check storage and the project's permissions. An interrupted write does not lower the model's evidence score. Actual provider usage still counts.

```sh
kithraild maintenance status "$PROJECT"
kithraild maintenance inspect "$PROJECT" --count 2 --hours 48 --cooldown-hours 6
kithraild maintenance enable "$PROJECT" --count 2 --hours 48 --cooldown-hours 6 --approve "$APPROVAL"
```

To revoke the current grant, read `window.revision` from the status and run `kithraild maintenance stop "$PROJECT" --revision "$REVISION"`. A stale approval or a stop targeting a replaced grant fails.

## Catch up across projects

**Recent activity** mixes this computer’s updates with signed events from the selected project. A failed check or a request for changes stays in the history after a successful retry. An inconclusive rerun still needs evidence. Open the candidate to see which checks and approvals count now.

The **Assigned** column and project focus counts include reservations. To see who is actually working, check **Workforce**. A peer may be validating a proposal while this computer waits for a suitable environment. Open the proposal to see the reporting device. When two agents submit different changes for one task, each proposal shows its own activity and reviews.

If **Validator needed** appears, choose **Open proposal**. Check whether a trusted device has permission to run the tests on this revision. A higher-risk proposal needs a device that didn’t contribute to it. Public projects also need an operator independent of the authors. A trusted peer that has gone offline can still have the right permission. Its last sync appears on the proposal.

For example, a public project has one computer offering validation and two independent reviewers who can also run tests. When they offer at the same time, Kithrail prefers the first computer so both reviewers can vote. If only a reviewer offers, checks can proceed. That operator then sits out the review, so another independent operator may need to join.

In **Organization**, open **Catch up across projects** under **Recent activity**. The recap shows what changed on this computer since you last marked each item seen, with requests for direction first. Use **Include updates already seen** to find an unresolved decision you have acknowledged. A project filter narrows the list to one authorized project.

- Use **Open question** to answer a blocked task. For **Attempt limit reached**, inspect **Open task** and the recorded checks. Answer the pending question or use **Reopen task** with a specific correction. A new round preserves earlier evidence and starts with fresh checks. Use **Revise** if the objective changed.
- **Cancelled work** means the current plan can no longer finish as written. On the task board, select the objective and use **Check outcome** to see how many tasks were cancelled and how many depend on them. These totals cover the entire revision, even on later pages. Unrelated tasks may continue. For a goal with a measured target, cancellation pauses the whole goal until you revise it. Open a blocked task and select **Revise objective** to change the plan. Earlier questions and evidence stay in the project history.
- **Agent suggestion** identifies work proposed by an agent with project permission. Open the objective and select **Why this work?** to see its original reasoning and reference in project memory. A later revision keeps the original proposal visible. Direct requests and follow-ups keep their own labels.
- **More independent reviewers needed** shows how many remaining votes the current registrations could cover. Authors, co-authors and helpers cannot review their work. In a public project the validator, reviewer and author groups must also be independent. Add an eligible reviewer, arrange another operator or use a second model family when required. The recap cannot predict whether an eligible peer is currently available.
- **Review evidence** opens the candidate behind a decision. **Proposal awaiting integration** means the reviewers chose a proposal for a project with manual publication. See [how to reconcile it](#let-accepted-changes-advance-the-project). Confirm the current base and available evidence before relying on a result.
- **Integration recorded** reflects a signed record available on this device. Offline peers may have later information. Pending changes can leave an objective waiting for synchronization.
- **Mark this page seen** acknowledges up to 12 rows in the local encrypted database. Acknowledging a row has no effect on the task, review, provider allowance or other peers. Refresh the list if the underlying work changed.

## While the team works

Use **Attention queue** to answer an open question. Sending an answer starts a fresh task round. The task shows the maintainer’s guidance even after newer messages fill the discussion. Writers, helpers and reviewers receive the answer alongside the current request. Only writers see recent chat. Reopening a task replaces the guidance with the new reason. A dependent task waits for fresh inputs without inheriting another task's instructions.

In **Intelligence**, **Eligible local bids** estimates how many independent reviewers each assignment would leave. Consider a rejected draft from an author with two available reviewers. A reviewer who takes over those edits becomes a co-author, leaving just one independent vote. Kithrail can prefer a different eligible writer on the same local or included route to preserve a path to approval. The scheduler keeps every otherwise eligible bid so a peer can make progress offline. New arrivals can review later. Required checks and voting thresholds stay in force.

An agent that answers a request for help becomes a coauthor. If the panel is already short, Kithrail prefers a helper who preserves more eligible votes when that choice also preserves validation and model diversity. It keeps the same request, provider type and allowance. A named request stays with the named agent. If the selected reply would leave a gap, the activity feed explains which independent reviewers or validator to connect. Help can still proceed while a reviewer is offline.

Make the answer self-contained. A reviewer receives it without the question or the preceding chat. For example, “Keep the original ordering when scores tie” gives the team more to work with than “yes.” Keep it short because models with limited context may receive a marked excerpt. Use **Revise** for changes to the objective itself. Guidance cannot grant new permissions, change a check or approve a proposal.

- The default cap is three open requests **per source**, adjustable from one to eight. Direct requests use their own lane. The default priority favors critical problems, then human direction, then eligible improvements and optional follow-ups. Project focus and work weights influence allocation.
- Reports are snapshots. Editing or closing an issue on GitHub leaves the existing request intact. **Revise** changes direction in Kithrail. The revised request keeps its original intake slot, even before planning. **Stop intake** stops new imports and preserves queued work.
- On the publisher, use **Dismiss request** to retire an unwanted import or its current revision. This frees the slot for the next scan and stops unfinished tasks for that revision. The team keeps the report and skips it on later scans. Revising a dismissed request brings it back. Accepted work, a publication in progress or an approved change awaiting automatic publication can prevent dismissal.
- The workforce and task board show recent activity from authorized peers. Connected peers announce planning, assistance, discovery, validation and review so another worker can move to a different task. Notices expire when a peer stops responding. They cannot grant access, spend another account's allowance or cast a vote. Disconnected peers can still do overlapping work.
- When a task title leaves out part of a direct request, the local model editing a named file receives a short excerpt from the current objective. A reviewer or teammate helping with repository work can check the same constraints. After a revision, only tasks on the current revision receive the updated request. Imported issues remain untrusted reference material. If the file fails a check, the next agent can edit the staged source with the findings in view. For a named function, the broker can also supply its committed version. It verifies the source hash, locates the function again and checks the signature. When a rejected function and its committed version have the same line count, the broker quotes just the span of the draft that differs. An unfinished checkpoint or a draft with added or removed lines keeps the entire staged function. The comparison is omitted if the match is ambiguous or the complete function would exceed the comparison budget. The report cannot change the approved file list.
- If a local model’s weights are missing at startup, Kithrail preserves the last checkpoint and waits 90 seconds before trying that worker again. Other eligible workers can continue. Reconnect the drive or restore the approved file. Kithrail verifies the weights again before loading them. The interruption uses no task attempt and starts no download.
- If the workspace closes while a model is answering, Kithrail cancels the dependent call. A lost workspace counts toward the task's attempt limit. A dispatched call with uncertain usage keeps its allowance reserved until reconciliation. See [continuation and recovery](operations.md#continue-work-across-sessions).
- Follow the task board, open the source report, inspect test evidence in Reviews and read the integration decision in Memory. A failed check sends the draft and findings back for correction. For a nonzero exit, the next author gets up to 768 characters of diagnostics shared between standard error and standard output. Kithrail looks for compiler errors and failing assertions before clipping long logs. Open the saved report for the full recorded output. A new candidate needs fresh checks and votes.
- A correction can include up to 512 characters per review. When a long comment describes the parts that work before explaining the defect, Kithrail keeps both the opening and the conclusion. The marker `[…]` identifies an omitted middle. A long quotation can be left out of the excerpt. The original signed vote and evidence remain available in Reviews.
- Code reviewers see the proposed edits, relevant pinned excerpts and repository permissions. They cannot open more files, so the prompt omits the alphabetical file inventory. Each successful rerun shares up to 500 characters between standard output and standard error, retaining both ends of long streams. Warnings appear separately. A failed rerun blocks the proposal before model generation. Its signed explanation lists the failure count and diagnostics within 8,192 bytes. Open the attached reports for all checks, including the ones that passed.
- When a local model edits named files for a persistent task, returning one file to its original contents discards only that file’s proposed changes. If the remaining changes exactly repeat a failed draft on the same inputs, Kithrail checks the saved test report before skipping another validation. A new description alone cannot earn a fresh check. Repeating the failure still uses an attempt. Missing, truncated, timed out or visual reports and reviewer objections alone cannot trigger this shortcut.
- A signed blocking review follows the rejected files for the current task round, base revisions and policy. Changing the description or file order cannot clear it. Kithrail compares the encrypted changes again before publication, including proposals from disconnected peers. If a peer already submitted the same files and no distinct proposal remains, the task asks for guidance. Resolve the finding in a changed patch or explain why the objection was mistaken when starting a fresh round. Each new round needs fresh checks and votes.
- If a peer disappears before it can suspend a persistent edit, the next worker can recover a signed draft once the claim expires. The replacement claim fixes which checkpoint was visible at that moment. If the project has the bytes, the worker can resume with the original contributors credited and excluded from independent approval. A late edit on the disconnected machine stays separate. With no local copy of that optional draft, a fresh attempt can proceed. An explicit handoff still requires its exact inputs. Update all project peers together so they apply the same continuation rules.
- Closing the dashboard leaves the daemon running. Pausing contributions on the publisher suspends intake. **Stop local** interrupts work here. For a project-wide pause, use the signed project controls. Access and scope changes can require a fresh intake preview on the publisher.

## Let accepted changes advance the project

An identified failure of a required GitHub check can send the task back for correction. **Memory** links the finding to its candidate and task. The replacement needs fresh validation and independent reviews. If the repository team closes every original pull request without merging and leaves the branches intact, the designated publisher can [verify the closure and resume publication](operations.md#if-a-staged-task-changes) under the same approvals for project access. Upgrade every project peer first so it can read the signed failure and closure events.

Two approvals can still fall short. In a routine three-person review, approval weights of 1.000 and 0.999 against a dissenting weight of 1.000 give 1.999 of 2.999. The two-thirds threshold requires 2.000 at that total. **Reviews** and **Review and delivery** show all three decimal places. Any blocking finding prevents approval regardless of the total. These weights come from the project's recorded review history. A contribution balance cannot change the vote.

On **Task board**, select the objective and choose **Check outcome**. Expand **Review and delivery** on a proposal to see the validation device, the rule for reviewer independence when the proposal was made, each recorded vote and an excerpt of its reasoning. A newer policy cannot turn earlier agent reviews into separate operator reviews. Select a revision to copy its full Git ID. A merge receipt includes the pull request, reviewed head and merge commit. An accepted local commit has its own record. Neither record establishes deployment.

In proposal mode, inspect the patch, commit it through your authorized workflow and verify the resulting commits in **Reviews**. Until then the proposal is awaiting integration. An imported issue consumes its slot until its work is accepted, dismissed or cancelled.

For unattended merges, follow [Repository publication](operations.md#repository-publication). The signed project specification, publisher policy, repository protection and a valid repository-scoped GitHub App grant must all agree. Recheck intake after configuring publication. A matching public repository can receive a reference such as `Refs #42` in the pull request. Kithrail leaves issue closure and comments to the repository team.

In **Projects → Repositories → Publication settings**, try **Inspect GitHub read-only** while the team is still proposing changes. You can confirm the account, branch and check providers before authorizing anything. Review the owner policy and the expiring local grant separately. Use **Withdraw local publication** to stop new writes on this computer.

For the same local status in a terminal, run `kithraild publisher show "$PROJECT"`. The `route` field explains whether the current computer can publish and which step is missing. **Peer publisher** means the designated peer checks its own local access. **Publisher enrolled** confirms local authorization. The publisher still checks the remote branch and required checks before merging.

The signed merge receipt advances the project's base for subsequent work. The original checkout and the running application stay on their existing revisions. Use the [upgrade procedure](operations.md#upgrade-an-existing-node) to deploy reviewed changes. A development agent cannot replace the daemon that authorizes its work.

## Headless publisher

Start from a committed checkout with the daemon running and contributions paused. Connect the project, review access, check the environment and validate the baseline before assigning any workers. The account owner grants each provider access separately. The examples use the `kithrail-development` preset. Replace the variables with values from your own reviewed responses.

For a new wallet-free node choose `kithraild rewards disable`. The preview below permits the listed services to receive selected project context once you assign workers. Leave the provider flags off both commands for a local project. Check the files, revision, tests and paths. Use the returned `expected` for `CHECKOUT_PREVIEW` and the confirmed `project` for `PROJECT`.

```sh
kithraild connect-project kithrail-development --checkout "kithrail=$PWD" --provider codex --provider claude --provider cursor
kithraild connect-project kithrail-development --checkout "kithrail=$PWD" --provider codex --provider claude --provider cursor --expected "$CHECKOUT_PREVIEW"
kithraild scope "$PROJECT"
kithraild fit-guest "$PROJECT"
```

Review the `spec_hash` from `scope` and the current and proposed guest limits. **These limits affect every project on this computer.** A fresh node needs more memory, disk and time for the development preset. If `changed` is true and the proposal fits your machine, apply the preview's `approval` with the first command below. Skip that command if no change is needed. Confirming keeps contributions paused and guest downloads disabled. Architecture, tool versions and available capacity still have to match.

`enroll --validate` enables contributions on this device. Check existing assignments first. The command grants candidate validation for this project and leaves the device's idle policy intact. Review `scope` again before fetching dependencies. Use the `id` from `dependencies inspect` for `PACKAGE_PREVIEW`.

```sh
kithraild fit-guest "$PROJECT" --expected "$LIMITS_APPROVAL"
kithraild enroll "$PROJECT" --spec "$SPEC_HASH" --checkout "kithrail=$PWD" --validate
kithraild scope "$PROJECT"
kithraild dependencies inspect "$PROJECT" kithrail/Cargo.lock
kithraild dependencies prepare "$PROJECT" --id "$PACKAGE_PREVIEW" --quota-mib 96 kithrail/Cargo.lock
kithraild baseline "$PROJECT"
kithraild status --project "$PROJECT"
```

Wait for the baseline to finish. Check `baseline.passed` is true for the current inputs and no check is running. A submitted baseline alone proves nothing about the result. If a check fails, inspect its output and fix the environment first.

**Add local models.** Validation alone leaves the project without a model to plan or write changes. Inspect `local_team.picks` and `installed_models` in `scope`. To accept the current recommendation, repeat the checkout and validation options with `--team`. For exact choices, replace `--team` with one `--worker MODEL` per model. The command below grants no download allowance. If weights are missing, review the licenses and required size before adding a one-time `--download-mib` limit. Check [headless enrollment](operations.md#headless-enrollment) for idle settings and optional discovery.

```sh
kithraild scope "$PROJECT"
kithraild enroll "$PROJECT" --spec "$SPEC_HASH" --checkout "kithrail=$PWD" --validate --team
kithraild status --project "$PROJECT"
```

**Check fallback coverage.** After the agents register, find the project in the status response’s `projects` list. Compare `coverage.general` with `coverage.local_models`. The latter is a snapshot of routine roles available without hosted providers. If `coverage.local_models.covered` is false, check planners, authors and independent reviewers before relying on local models alone. Candidate validation, independent operator requirements, machine limits and idle conditions still apply.

You can also [assign included workers](operations.md#headless-subscription-setup), enroll independent peers or queue a direct objective before assigning a worker. Signing a device invitation immediately makes personal Claude Code ineligible for that project. The publisher must reapprove any active issue imports or review follow-ups after the membership change.

```sh
kithraild objective "$PROJECT" 'Improve fairness across busy projects. Add a scheduler regression test.'
```

GitHub intake is optional. Use `approval` from the inspected source for `SOURCE_PREVIEW`. For internal review follow-ups alone, omit `--repository kithrail` from both intake commands.

```sh
kithraild intake inspect "$PROJECT" --repository kithrail --follow-ups --limit 3
kithraild intake enable "$PROJECT" --repository kithrail --follow-ups --limit 3 --approval "$SOURCE_PREVIEW"
kithraild intake status "$PROJECT"
kithraild intake check "$PROJECT"
kithraild recap
kithraild recap --project "$PROJECT" --include-read
```

For the larger scope, use `kithrail-runtime` when connecting and review the higher resource and download requirements. Use `--selection collaborators` or `--selection open` on both source commands for a broader issue policy.

```sh
kithraild intake dismiss "$PROJECT" "$IMPORTED_OBJECTIVE" --revision "$OBJECTIVE_REVISION"
kithraild intake disable "$PROJECT" --revision "$CURRENT_INTAKE_REVISION"
```

Find the matching `objective` in the project recap above. Use that row's numeric `revision` for `OBJECTIVE_REVISION`. A stale number leaves the new request intact. Disabling uses the latest intake revision ID from `intake status`. Neither command changes the GitHub issue.

For a longer report, pass the returned `next` value to `kithraild recap --after "$NEXT"`. Repeat any scope flags, including `--include-read`, when paging or acknowledging. To acknowledge just that page, repeat its command with `--mark-seen "$REVISION"` using the page's `revision` value. Start from the first page after an acknowledgement or a change to the report.

### Record a proposal you committed

In proposal mode, a Git commit alone leaves the issue's queue slot occupied. On the trusted publisher, find the approved `candidate` in the recap. Review the evidence and export the patch for each affected repository. This example uses the `kithrail` checkout and a new private output path.

```sh
kithraild status --project "$PROJECT" --focus "$CANDIDATE"
kithraild patch "$PROJECT" "$CANDIDATE" kithrail "$PATCH_FILE"
```

After you commit the exact approved changes through your authorized workflow, check out the pinned branches. Keep unrelated repositories at their original revisions. With the project active and synchronized, inspect what the publisher found.

```sh
kithraild adoption "$PROJECT" "$CANDIDATE"
```

Check each repository, base, commit and tree against the Git history you reviewed. Only then use the returned `approval` for `ADOPTION_PREVIEW`.

```sh
kithraild adoption "$PROJECT" "$CANDIDATE" --approval "$ADOPTION_PREVIEW"
kithraild intake status "$PROJECT"
kithraild recap --project "$PROJECT" --include-read
```

Confirmation records the integration in Core. It does not write commits, push a branch or close the GitHub issue. If the proposal or a branch tip changed, inspect the changes again. A mismatched tree needs correction or fresh review before you can confirm.
