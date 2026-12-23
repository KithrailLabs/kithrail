# Continuous work on Kithrail

Give the team an outcome in the dashboard or mark a public GitHub issue for the team. The publisher brings selected reports into the same signed queue that holds your requests. Any eligible machine can then plan, implement or review. With publication enabled, the team can move on to the next change from the newly accepted revision.

For a first mixed team, [try the paused coding example](getting-started.md#try-providers-together-before-opening-a-repository). It needs no checkout or Git credentials. You can check provider assignments and validation on the built-in exercise before sending any project code.

## Connect the checkout once

Use one project for a given branch. When you add another computer, [join that project](operations.md#connect-a-second-device) so the machines share one history, one queue and one publication policy.

1. Open **Projects → Create project → Import ProjectSpec → Kithrail source**. Choose the narrowest scope that covers the work. The table below lists the two general development options. The smaller [test and scheduler exercises](operations.md#use-kithrail-on-its-own-source) also work for a first run.
2. Choose a local checkout of the public repository. Review **Provider permissions** and **Project model licenses**. Preview the commit and file access, then choose **Connect project**. Uncommitted edits stay outside the project. The initial mode is proposals only.
3. In **Projects → Set up environment**, enable candidate checks on at least one trusted device. Each device that runs checks needs a compatible private guest. Use **Prepare Rust dependencies** to review the selected lockfile and approve a bounded download on each build node. The registry is cached locally. The guest compiles offline.
4. Run a baseline with the pinned inputs. Resolve any failed check or missing tool before spending model capacity. For another device, share a scoped snapshot or connect an equivalent committed checkout.
5. Connect [authorized providers](operations.md#authorized-providers) in **Workforce** and confirm which models can contribute to the project. [Find models for my team](models.md#find-models-for-my-team) can fill gaps with local workers. Each eligible agent can help wherever its results are strongest. Open **Setup guide** to check local coverage, validation and allowances. Set [active agents per provider](operations.md#active-agents-per-provider) and [project focus](focus.md) before enabling contributions.

| Scope | Eligible changes | Required check | Minimum per guest |
| --- | --- | --- | --- |
| **Develop Kithrail** | Scheduling, focus, source search, symbol matching, editing context, avatars and related tests | Six Rust crates | 2 cores, 2 GiB RAM, 2 GiB disk, 192 MiB transfers, 20 minutes |
| **Develop runtime** | The smaller scope plus planning, work allocation, agent coordination, role coverage and runtime tests | Sixteen Rust crates including the daemon runtime and its dependencies | 2 cores, 3 GiB RAM, 6 GiB disk, 512 MiB transfers, 40 minutes |

The larger scope needs the guest's OpenSSL development libraries. Both scopes use Rust 1.99.1, Python 3.12.16 and an embedded verification script. Cargo verifies the reduced dependency set against the approved lockfile. The exact writable paths are visible before enrollment. Manifests, isolation, credentials, billing, publisher code and the verifier remain read-only. Adding a writable path requires a new review of project access.

Both presets include `crates/windows` as a protected input. Cargo reads platform-specific dependency manifests even when the guest runs Linux. The native Windows jobs exercise that platform's implementation. For a checkout that predates the Windows crate, use the matching older project specification or select a newer commit and review the updated inputs before running a new baseline.

## Start work

**Direct request.** In **Projects → Continuous work**, select **New request**. Describe the outcome and how you would verify it. For example, “In the scheduler, preserve priority for critical fixes when a second project becomes busy. Cover the change with a regression test.” Use **Submit and add another** to build a backlog. Direct requests work with all optional sources off.

**GitHub issues.** On the designated publisher, choose **Choose sources**, select the public repository and decide which reports should enter the queue. Use **Preview sources** to review the repository identity and the first page, then **Enable continuous work**.

| Selection | Who can introduce work |
| --- | --- |
| Only issues labelled `kithrail` | People who can apply that label. This is the default. |
| Owners, members and collaborators | Issue authors reported in one of those GitHub associations. |
| All eligible public issues | Anyone able to file an issue. This can use your authorized compute and provider allowances. |

The publisher reads the [public GitHub issues API](https://docs.github.com/en/rest/issues/issues#list-repository-issues) without provider or Git credentials. It checks the repository ID, scans one page of up to 20 open entries every 15 minutes and observes GitHub backoff. **Check now** requests an earlier scan. Pull requests, locked reports, malformed input and reserved operations are excluded. Reports need a plain title of at most 512 bytes and a body of at most 8,192 bytes. An inspection contacts GitHub even with peer networking off. Leave the issue source off to avoid polling GitHub. The original title and description travel together. Planners can use the description as context. If the planner is unavailable, the built-in rules use the headline for one task so logs and reproduction steps do not become separate assignments.

**Review follow-ups.** Enable this source on its own or alongside issues. An independent reviewer can approve a correct routine change and suggest a separate improvement with a concrete verification criterion. After every task in the objective has been accepted, at most one suggestion per accepted change becomes a new lower-priority request. The reviewer’s suggested change becomes the task and its verification instruction becomes a required acceptance criterion. Kithrail reuses the original task’s domain and resource requirements without another planning call. Follow-ups cannot generate another chain. A defect that affects correctness still blocks acceptance and goes back for correction.

Kithrail skips common English declines such as “No further changes are needed” when looking for new work. This leaves the slot open for another reviewer’s suggestion and preserves the original vote. The filter cannot recognize every way to decline or assess how useful a suggested task will be.

## While the team works

Use **Attention queue** to answer an open question. Sending an answer starts a fresh task round. The task shows the maintainer’s guidance even after newer messages fill the discussion. Writers, helpers and reviewers receive the answer alongside the current request. Only writers see recent chat. Reopening a task replaces the guidance with the new reason. A dependent task waits for fresh inputs without inheriting another task's instructions.

Make the answer self-contained. A reviewer receives it without the question or the preceding chat. For example, “Keep the original ordering when scores tie” gives the team more to work with than “yes.” Keep it short because models with limited context may receive a marked excerpt. Use **Revise** for changes to the objective itself. Guidance cannot grant new permissions, change a check or approve a proposal.

- The default cap is three open requests **per source**, adjustable from one to eight. Direct requests use their own lane. The default priority favors critical problems, then human direction, then eligible improvements and optional follow-ups. Project focus and work weights influence allocation.
- Reports are snapshots. Editing or closing an issue on GitHub leaves the existing request intact. Use **Revise** in Kithrail to change direction. Use **Dismiss request** to retire an unwanted import before integration. The team remembers the report and skips it on future scans. A direct revision brings it back. **Stop intake** stops new imports and preserves queued work.
- The workforce and task board show recent activity from authorized peers. Connected peers announce planning, assistance, discovery, validation and review so another worker can move to a different task. Notices expire when a peer stops responding. They cannot grant access, spend another account's allowance or cast a vote. Disconnected peers can still do overlapping work.
- When a task title leaves out part of a direct request, the local model editing a named file receives a short excerpt from the current objective. A reviewer or teammate helping with repository work can check the same constraints. After a revision, only tasks on the current revision receive the updated request. Imported issues remain untrusted reference material. If the file fails a check, the next agent can edit the staged source with the findings in view. For a named function, the broker can also supply its committed version. It verifies the source hash, locates the function again and checks the signature. When a rejected function and its committed version have the same line count, the broker quotes just the span of the draft that differs. An unfinished checkpoint or a draft with added or removed lines keeps the entire staged function. The comparison is omitted if the match is ambiguous or the complete function would exceed the comparison budget. The report cannot change the approved file list.
- If the workspace closes while a model is answering, Kithrail cancels the dependent call. A lost workspace counts toward the task's attempt limit. A dispatched call with uncertain usage keeps its allowance reserved until reconciliation. See [continuation and recovery](operations.md#continue-work-across-sessions).
- Follow the task board, open the source report, inspect test evidence in Reviews and read the integration decision in Memory. A failed check sends the draft and findings back for correction. For a nonzero exit, the next author gets up to 768 characters of diagnostics shared between standard error and standard output. Kithrail looks for compiler errors and failing assertions before clipping long logs. Open the saved report for the full recorded output. A new candidate needs fresh checks and votes.
- A correction can include up to 512 characters per review. When a long comment describes the parts that work before explaining the defect, Kithrail keeps both the opening and the conclusion. The marker `[…]` identifies an omitted middle. A long quotation can be left out of the excerpt. The original signed vote and evidence remain available in Reviews.
- Code reviewers see the proposed edits, relevant pinned excerpts and repository permissions. They cannot open more files, so the prompt omits the alphabetical file inventory. Each successful rerun shares up to 500 characters between standard output and standard error, retaining both ends of long streams. Warnings appear separately. A failed rerun blocks the proposal before model generation. Its signed explanation lists the failure count and diagnostics within 8,192 bytes. Open the attached reports for all checks, including the ones that passed.
- When a local model edits named files for a persistent task, returning one file to its original contents discards only that file’s proposed changes. If the remaining changes exactly repeat a failed draft on the same inputs, Kithrail checks the saved test report before skipping another validation. A new description alone cannot earn a fresh check. Repeating the failure still uses an attempt. Missing, truncated, timed out or visual reports and reviewer objections alone cannot trigger this shortcut.
- A signed blocking review follows the rejected files for the current task round, base revisions and policy. Changing the description or file order cannot clear it. Kithrail compares the encrypted changes again before publication, including proposals from disconnected peers. If a peer already submitted the same files and no distinct proposal remains, the task asks for guidance. Resolve the finding in a changed patch or explain why the objection was mistaken when starting a fresh round. Each new round needs fresh checks and votes.
- Closing the dashboard leaves the daemon running. Pausing contributions on the publisher suspends intake. **Stop local** interrupts work here. For a project-wide pause, use the signed project controls. Access and scope changes can require a fresh intake preview on the publisher.

## Let accepted changes advance the project

Two approvals can still fall short. In a routine three-person review, approval weights of 1.000 and 0.999 against a dissenting weight of 1.000 give 1.999 of 2.999. The two-thirds threshold requires 2.000 at that total. **Reviews** and **Review and delivery** show all three decimal places. Any blocking finding prevents approval regardless of the total. These weights come from the project's recorded review history. A contribution balance cannot change the vote.

On **Task board**, select the objective and choose **Check outcome**. Expand **Review and delivery** on a proposal to see the validation device, the rule for reviewer independence when the proposal was made, each recorded vote and an excerpt of its reasoning. A newer policy cannot turn earlier agent reviews into separate operator reviews. Select a revision to copy its full Git ID. A merge receipt includes the pull request, reviewed head and merge commit. An accepted local commit has its own record. Neither record establishes deployment.

In proposal mode, inspect the patch, commit it through your authorized workflow and verify the resulting commits in **Reviews**. Until then the proposal is awaiting integration. An imported issue consumes its slot until its work is accepted, dismissed or cancelled.

For unattended merges, follow [Repository publication](operations.md#repository-publication). The signed project specification, publisher policy, repository protection and a valid repository-scoped GitHub App grant must all agree. Recheck intake after configuring publication. A matching public repository can receive a reference such as `Refs #42` in the pull request. Kithrail leaves issue closure and comments to the repository team.

In **Projects → Repositories → Publication settings**, try **Inspect GitHub read-only** while the team is still proposing changes. You can confirm the account, branch and check providers before authorizing anything. Review the owner policy and the expiring local grant separately. Use **Withdraw local publication** to stop new writes on this computer.

For the same local status in a terminal, run `kithraild publisher show "$PROJECT"`. The `route` field explains whether the current computer can publish and which step is missing. **Peer publisher** means the designated peer checks its own local access. **Publisher enrolled** confirms local authorization. The publisher still checks the remote branch and required checks before merging.

The signed merge receipt advances the project's base for subsequent work. The original checkout and the running application stay on their existing revisions. Use the [upgrade procedure](operations.md#upgrade-an-existing-node) to deploy reviewed changes. A development agent cannot replace the daemon that authorizes its work.

## Headless publisher

Run the commands from a committed checkout with the daemon running. Replace each placeholder with a value from the previous reviewed response. The account owner grants access to specific models separately.

```sh
kithraild connect-project kithrail-development --checkout "kithrail=$PWD" --provider codex --provider claude --provider cursor
kithraild connect-project kithrail-development --checkout "kithrail=$PWD" --provider codex --provider claude --provider cursor --expected "$CHECKOUT_PREVIEW"

kithraild dependencies inspect "$PROJECT" kithrail/Cargo.lock
kithraild dependencies prepare "$PROJECT" --id "$PACKAGE_PREVIEW" --quota-mib 96 kithrail/Cargo.lock
kithraild baseline "$PROJECT"

kithraild objective "$PROJECT" 'Improve fairness across busy projects. Add a scheduler regression test.'
kithraild intake inspect "$PROJECT" --repository kithrail --follow-ups --limit 3
kithraild intake enable "$PROJECT" --repository kithrail --follow-ups --limit 3 --approval "$SOURCE_PREVIEW"
kithraild intake status "$PROJECT"
kithraild intake check "$PROJECT"
```

For the larger scope, use `kithrail-runtime` when connecting and review its larger download allowance. Omit the provider flags to keep the project local. Use `--selection collaborators` or `--selection open` on both source commands for a broader issue policy. Omit `--repository kithrail` and keep `--follow-ups` to avoid any GitHub reads.

```sh
kithraild intake dismiss "$PROJECT" "$IMPORTED_OBJECTIVE" --revision 1
kithraild intake disable "$PROJECT" --revision "$CURRENT_INTAKE_REVISION"
```

The dismissal uses the objective's numeric revision. Disabling uses the latest intake revision ID from `intake status`. Neither command changes the GitHub issue.
