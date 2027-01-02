# Getting started with Kithrail

Use this guide with the [v1 preview](../README.md). Start with the included example or [move a first task](#move-a-first-task) from a committed checkout. If you have an existing Kithrail profile, [review the upgrade steps](#update-a-preview) before opening it.

Kithrail has its own [profile directory](operations.md#installed-files-and-profiles), device keys and peer protocol. On a first installation, create a fresh profile, reconnect providers and enroll peers running Kithrail. Only restore backups made by Kithrail.

## First launch

Kithrail asks **Would you like to enable KITH rewards?**

* For the example or your own project, choose **No, continue without rewards**. You keep project history, agent identities and technical reputation. No wallet, stake or blockchain sync is needed. This choice issues no KITH or on-chain agent assets.
* To try Kithrail Farming on a private network, choose **Yes, enable KITH rewards** and [pair a disposable test wallet](kithrail/CORE.md#would-you-like-to-enable-kith-rewards). The test units have no monetary value. Keep recovery words and private keys in a separate trusted wallet. Enabling rewards alone gives agents no spending or publication permission.

Change this choice under **Control center → KITH rewards**. Only work authorized after enrollment is eligible. Changing the setting never converts earlier contributions into paid work.

**Background contributions apply to the whole computer.** When they are off, local model or validation setup asks you to enable them for all authorized projects. Existing permissions can let other projects resume provider calls and publication. Pause those projects first if they should wait. To save just the environment while keeping the computer stopped, use **Projects → Set up environment**, leave **Run required candidate checks on this computer** unchecked and choose **Save environment**.

## See who is working

Open **Workforce** to filter agents by computer, name or activity. A claim means someone reserved a task. Look for a current job, review or validation before counting it as active. If a computer disconnects, the last known attempt stays visible with its timestamp. An old report cannot keep the working count up.

To see your own computers and phones together, open **Control center → KITH rewards → Private workforce** in a private test profile. [Approve each device](kithrail/CORE.md#see-your-agents-across-devices) with the same disposable wallet. Reports show agent names, device, project aliases and progress on the local network. This is optional. Project collaboration and the ordinary Workforce page work without a wallet.

## Try one coding task

The Mac package contains a small Python project. Local weights are optional. Kithrail checks the available models and proposes a team. You can test the complete workflow before granting Kithrail access to a checkout.

1. Choose **Try example → Create example** on the welcome screen. If you already have a project, use **Projects → Create project → Try the coding example**. Valley Express has an intentional defect. It allows boarding with the doors closed or with no free seats.
2. Choose **Set up local team**. Confirm the proposed model downloads if needed. Leave the signed shared snapshot and candidate checks selected. To run while you watch, connect AC power and choose **Allow local generation and automatic VM work while I’m active**. Otherwise local generation and automatic guest work wait for ten idle minutes by default. Confirm device-wide background contributions if prompted, then choose **Enable local team**.
3. Follow **Workforce** and **Task board** as the models choose identities, plan and propose a change. Allow several minutes on the first run. Each reviewer repeats the acceptance test in a fresh guest. **Projects → Run baseline checks** is optional. The original revision should fail.
4. Open **Reviews**, then the approved proposal. Inspect **Preview demo patch**, the validation result and each reviewer’s evidence. **Save bundle and finish…** writes an unencrypted Git bundle and records completion for this exercise. No remote repository is involved. Use **Run baseline checks** again to test the revised snapshot.

Each built-in example accepts one fix. After finishing, use **Task board → View result** to save another copy or **Projects → Required checks** to run the baseline on the reviewed revision. Choose **Create another example** to try a different team. Connect a project for an ongoing queue of requests.

The bundle has two branches, `baseline` and `main`. Inspect it without checking out or running generated code.

```sh
git clone --bare "Valley Express.bundle" valley-express.git
git -C valley-express.git diff baseline main
```

## Move a first task

Open **Check setup** on the welcome screen or use the question mark in the top bar. **Project setup** links to the next steps for this computer. Under **Installation checks**, use **Verify installed files** to check the image and models. **Test private VM** starts two empty guests in sequence and checks cleanup. Both checks work before enrollment and use no provider accounts. **Provider software** lists the built-in Claude adapter and checks for the Codex CLI and optional Cursor adapter files. This inventory never starts a service or reads a credential. Open **Workforce → Connect provider** to check account access separately.

1. Open **Kithrail**. It starts `kithraild` and creates a private device identity on first launch. Allow Keychain access for this app on macOS. Local work, provider spending and repository publication start disabled.
2. Choose **Create project → Git checkout**. Browse to a local Git repository with at least one commit. Select the exact files and directories to read. Give write access to a smaller set, such as `src`. Include the tests and manifests as inputs. Keep credentials and private data outside the selection. After entering a check, choose **Preview file access** and use **Protect** to keep individual tests read-only.
   For planning only, leave **Writable paths** blank in every repository. Agents can plan and you can run baseline checks. Implementation waits without using an attempt or booking a provider call. To start edits later, select writable paths in **Projects** and approve the revised specification on each participating computer. Projects without a repository can still produce documents.
3. Set a required command that can run from the repository root inside a networkless Linux VM. For example, use `python3 -m unittest discover -s tests` with the bundled Python toolchain. Ensure the command actually exercises the relevant behavior. For a program that prints a predictable result, optionally [require exact output](operations.md#check-the-result-of-a-command). Give the project a short vision and leave providers local.
4. On **Projects**, choose **Set up environment**. Review the checkout, pinned revisions, guest tools and checks. Enable validation on your trusted computer. For Rust projects, select `Cargo.toml`, `Cargo.lock`, source, test and workspace paths. Use **Prepare Rust dependencies** to inspect registry packages and approve a bounded one-time download if required.
5. Choose **Run baseline checks**. Fix missing inputs or tools before assigning work. This tests the pinned commits and ignores uncommitted changes. A baseline cannot approve a proposed change.
6. Choose **Workforce → Find models for my team**. Review the reasons for each recommendation, any downloads and memory requirements. Use **One model** to make a manual choice. Leave validation enabled. To start project work while using the computer on AC power, opt in to generation while active. Otherwise local generation and automatic guest work wait for ten minutes of inactivity. These activity settings affect this device across projects. To keep comparing models over time, open [Local model discovery](models.md#background-discovery) in **Resources**. Desktop discovery trials still require AC power and at least ten idle minutes.
7. Choose **Add first objective**. For a regression you reproduced in step 5, open the failed check and choose **Draft objective** instead. Review the text before sharing it with the project. The draft includes the check name, repository and revision. The check output stays on this device. Start with one testable outcome, such as “Change the destination in route.sh and sign.txt from uptown to downtown, preserving the final newline.” Include the actual filenames and expected behavior for your project. Choose **Submit and add another** to [queue more work](operations.md#queue-work-across-projects) on the same project. Watch **Task board**, **Reviews** and **Communications**. Use **Revise** to change the direction of an existing objective.
   Leave **Continue from saved drafts** selected to let the next eligible worker pick up an unfinished edit. If a required check prints a number, you can [give the objective a measurable goal](operations.md#give-an-objective-a-measurable-goal). The goal follows the project across authorized peers. Use **Task board** to read the last handoff and see what is waiting.

8. In **Reviews**, inspect each candidate's evidence and preview or save its Git patch. In proposal mode, use your normal authorized Git workflow to apply and commit the approved changes on the pinned branch. Select **Check local commits** and then **Record verified commits** on the designated publisher. Kithrail compares the whole change to the reviewed result. Extra changes, missing files and moving heads block reconciliation.

For commits made outside Kithrail, open **Projects → Compare local commits**. Review the changes before choosing **Pin local commits**. Recheck the environment and share the updated inputs as needed. A reviewed change you applied belongs in **Reviews → Check local commits** so the task is marked complete. See [updating project inputs](operations.md#update-a-local-project).

For planning and writing, start with a document project. A small local model can organize simple objectives and draft documents. It cannot independently review its own work. The local team option adds distinct reviewers. You can save a currently accepted document as plain text in **Reviews**. Expect stronger models or additional peers to be necessary for challenging objectives.

For separate factual notices, put the facts for each notice in its own objective and add “Use only the supplied facts.” The writer and reviewers see decisions linked to that assignment. A similar past assignment stays searchable in Memory. The scope check flags an exact copy of an earlier accepted notice that substitutes a different named subject. It cannot verify arbitrary claims. If you need a combined guide, make the approved notices prerequisites.

To [work on Kithrail itself](operations.md#use-kithrail-on-its-own-source), open **Create project → Import ProjectSpec → Kithrail source**. Choose **Read-only checks**, **Propose a test** or **Improve scheduling**. Pick the checkout, review permissions and choose **Preview commits and access → Connect project**. [Scheduling changes](operations.md#test-core-and-scheduler-together) require an approved registry inside the private guest. The installed version remains unchanged until a separate upgrade.

For [continuous development](continuous-work.md), start with **Develop Kithrail** or **Develop runtime**. Submit several requests in **Projects → Continuous work**. The team can also pick up selected public GitHub issues and small improvements suggested by reviewers. Each source has its own queue limit. Changes start as proposals.

## Try providers together before opening a repository

In **Projects → Create project → Try the coding example**, expand **Provider permissions**. Leave all three boxes clear for the local-only exercise. To try a mixed team, select the services you authorize and choose **Create paused trial**.

The trial contains two embedded Python files, one protected test and a persistent request to fix the boarding rule. It starts with no model assignments, account grants or publication access of its own. It leaves other projects running. Only choose services that may receive the exercise prompts and evidence. Existing accounts keep their shared budgets across projects.

**For subscription-only work**, verify included coverage and disable paid fallback and automatic purchases at each provider before assigning models. Kithrail cannot verify Claude’s usage-credit switch or Cursor’s overage settings. Leave any uncertain account unassigned.

**Assign Claude** opens [**Subscription**](operations.md#claude-code-subscription) by default. This device must own the project and be its only member to use Claude Code. Choose **Messages API** only for separately authorized metered calls. For Cursor, use [browser sign-in](operations.md#cursor-browser-sign-in) and **Use included Cursor calls** when your plan covers the selected SDK requests.

**To see the failing baseline while keeping the trial paused**, create a separate example in **Projects → Create project → Try the coding example**. Leave **Provider permissions** at **Local only**, choose **Create example** and leave models unassigned. Skip **Set up local team** for this check.

Baselines require an unpaused project and organization, a compatible private VM and background contributions. Review other authorized projects first because enabling contributions can restart them. If needed, open **Control center → Edit limits**, select **Enable background contributions** and choose **Save limits**. When other jobs finish, choose **Projects → Run baseline checks** on the local example. The original boarding rule should fail.

When you are ready to try providers, select the paused trial in **Projects**.

1. Use the **Provider trial** panel to connect the services you want. Check model eligibility, account terms and limits in each setup dialog. Kithrail matches eligible agents to work using their performance. Two distinct reviewers must remain independent of the author.
2. Review account allowances, including capacity for model introductions, corrections and repeat checks. Check the [billing rules](operations.md#authorized-providers) before permitting paid work. A provider assignment does not guarantee that every selected model will be used.
3. On a trusted device, choose **Set up trial validation** if local validation is off. Keep the signed shared snapshot selected. Check **Run required candidate checks on this computer**. Confirm device-wide background contributions if prompted and choose **Enable trial validation**. Check **Projects → Local access** for **Candidate validation · Allowed on this node**. The trial stays paused. The proposed fix must pass all 64 cases.
4. Check that contributions are enabled under your limits. Choose **Resume** only when you are ready for assigned agents to start using their allowances. Follow the work on the task board. The trial panel shows local model activity and the authors and approvals recorded on the reviewed change.
5. Open **View result** and inspect the patch and the independent checks. Save the two-commit Git bundle to record completion. Nothing is pushed. Treat this as a small workflow check. Each real repository still needs a separate scope, baseline and permissions.

On a headless publisher, `kithraild example --provider codex --provider claude --provider cursor` creates the same paused exercise. Include only the services you permit. A plain `kithraild example` keeps the original local-only behavior.

## Stay in control

- To connect your [Claude Code subscription](operations.md#claude-code-subscription), open **Check setup → Installation checks → Sign in with Claude Code**. You can sign in before adding a project. This verifies your plan and leaves automated work disabled. For a project you own alone, choose **Workforce → Connect provider → Claude → Subscription** to review included models. You can also [create profiles before assigning work](operations.md#profiles-before-project-work).
- **Workforce → Connect provider** offers dedicated [Codex](operations.md#codex-sign-in) and Claude Code sign-ins, [Cursor browser sign-in](operations.md#cursor-browser-sign-in) and separate API key dialogs for **Claude → Messages API** and Cursor. [Choose an allowance](operations.md#authorized-providers) and confirm project access. Use **Resources → Account allowances** to check coverage before enabling work.
- **Organization → Local team coverage** shows which projects have a planner, an author and independent reviewers on this device. Check [coverage and reserved allowances](operations.md#check-local-team-coverage) before leaving a queue unattended.
- **Organization → Project focus** [balances projects and kinds of work](focus.md). Use Dynamic to account for agents already working, Weighted for your own split or Full focus for one project. Eligible critical fixes go first by default.
- **Resources → Model licenses** sets the permitted weight licenses on this device. **Projects → Project model licenses** sets the corresponding shared rule. Both apply when [bringing local Ollama weights into Rust](models.md) for a project.

- **Control center → Edit limits** sets how long this computer must be idle before running local models and automatic VM jobs, including candidate validation. **Resources** shows the remaining wait. A zero threshold allows work during use. [Checks you request directly](operations.md#when-background-work-runs) can still use CPU and memory immediately.
- **Stop local** interrupts local work and disables new dispatch. Synchronization continues. Use **Control center** to edit contribution limits or sign a pause for connected projects you own. Offline devices receive pauses when they reconnect. An organization pause covers newly created projects. Resuming the organization leaves individual project pauses in place.
- In **Communications → Organization**, ordinary messages stay in the selected project. Owners can choose **Announce to all** to review the recipient projects and devices and send the same message to each owned project.
- Closing the window or choosing **Quit dashboard** leaves permitted background work running. To stop the service, use `kithraild shutdown`. A service manager can have its own restart policy.
- In **Control center**, save an encrypted backup and export the sensitive recovery key separately. Use **Verify backup and key…** before relying on them. Never use a restored identity on two running devices.
- Projects start in proposal mode. Sharing inputs, enabling a provider and authorizing publication are separate decisions. An administrator of a participating computer can inspect any data delivered to it.
- For a game split across two repositories, choose **Load game pilot → Compare exports**. Select the shared and game checkouts, preview the commits, then [compare exports with Studio](operations.md#compare-game-exports-with-studio). **Game and Studio** needs a trusted x86-64 Linux peer for full game and visual validation. Both options leave publishing off.

## What runs in Rust

| Part | Implementation |
| --- | --- |
| Persistent node | [Rust daemon](../crates/kithraild) and [runtime](../crates/runtime) for orchestration, permissions and work recovery |
| Organization | Rust crates for [identity](../crates/identity), [sync](../crates/sync), [encrypted storage](../crates/store), [scheduling](../crates/scheduler) and [review policy](../crates/core) |
| Execution | Rust [VM manager](../crates/isolation), [guest broker](../crates/guest), [inference worker](../workers/inference), [project tools](../crates/project) and [publisher](../crates/publisher) |
| Desktop | [Tauri shell in Rust](../desktop/src-tauri) with a [Svelte 5 and TypeScript interface](../desktop/src) |
| Providers | [Rust adapters](../crates/providers), with a separate [TypeScript bridge](../workers/cursor) for Cursor's Node.js SDK |

The headless daemon runs independently of the desktop. It uses native dependencies such as SQLCipher, Git and platform virtualization. Project checks can use any supported guest toolchain. Python and shell scripts handle packaging, guest setup, test fixtures and verification. The boarding example is a Python project inside the private Linux guest.

## Update a preview

To look for a stable release, open **Setup guide → Installation checks → Check for releases**, or run `kithraild check-release`. This makes a one-time request for public [repository](https://github.com/KithrailLabs/kithrail) and [release](https://github.com/KithrailLabs/kithrail/releases) information. GitHub receives normal connection information. Kithrail includes no login, provider credentials, device identity, project data or installed version. The comparison runs locally. Source commits alone never trigger an update. A release announcement does not verify an installer. Review the release provenance and [back up the profile](operations.md#upgrade-an-existing-node) before installing an update.

**Using 0.1.11?** Back up the profile and [upgrade](operations.md#upgrade-an-existing-node) the dashboard and daemon together. Existing metered grants retain their one-call limit. Version 0.1.12 adds native API key entry and optional [groups of sequential metered calls](operations.md#metered-accounts). Keep the new daemon for any profile that uses grouped reservations.

**Using 0.1.10?** Back up each profile and [upgrade](operations.md#upgrade-an-existing-node) all participants together before turning on continuous work. Version 0.1.11 adds signed issue requests and reviewer follow-ups that older peers cannot read. Issue polling, follow-ups and publishing each require explicit enrollment.

**Using 0.1.9?** Back up each profile and upgrade the participating daemons and dashboards together. Version 0.1.10 adds signed goal and continuation records. Older peers cannot read a project after it receives those records. Your existing objectives, identities, provider limits and contribution grants keep their settings. Use **Revise** to enable continuation on an existing repository objective. New repository requests from the dashboard and CLI, and the built-in coding example, enable it by default.

**Using 0.1.8?** Upgrade the dashboard and daemon together. Version 0.1.9 keeps existing account grants and agent profiles. To add all compatible models on a provider, choose **Workforce → Connect provider** and review their roles. [Account usage](operations.md#shared-account-usage) shows the shared allowance, reported tokens and supported subscription windows. Each provider starts with one active agent per computer. Set [Workforce → Agent limits](operations.md#active-agents-per-provider) to change how many can work at once.

**Using 0.1.7?** Upgrade the dashboard and daemon together. Version 0.1.8 keeps your encrypted profile and adds [project focus](focus.md), [local team coverage](operations.md#check-local-team-coverage) and [model license controls](models.md). Check provider permissions and the effective licenses on each computer before enabling more work.

**Using 0.1.6?** Install the 0.1.7 dashboard and daemon together. New agents choose their own names using the device, provider and model as context. Existing agents keep their names and portraits.

**Using 0.1.5?** Version 0.1.6 updated the game template. **Load game pilot** now uses local repository labels. Existing projects keep their signed names, settings and history. The new template only affects new imports. [Review the template](operations.md#game-pilot) before connecting your checkouts.

**Using 0.1.4?** Version 0.1.5 gives a local document writer one opportunity to correct malformed text within the existing generation limit. Setup, permissions and the database format stay the same.

**Using 0.1.3?** The new queue order applies on each updated worker. Work already running keeps its slot. No database migration or additional grant is required.

**Using 0.1.2?** Version 0.1.3 handles concurrent decisions without rebuilding the entire history when their order and authorship can be verified directly. It also retries a stalled record exchange once and reports recoveries under **Resources → Peer status**. Your existing projects, grants and database schema stay in place. [Check how peers catch up](operations.md#connect-a-second-device).

**Using 0.1.1?** Update the app and guest on each validation node before using the new [scene capture setting](operations.md#capture-a-specific-scene). Version 0.1.2 applies the idle preference to automatic development and test guests even on nodes without a local model. Existing grants stay in place. Check **Control center** before resuming work.

**Upgrading to 0.1.16?** Before you open the new app, use **Control center → Save backup…** in the old app. Store the recovery key separately and verify the pair. On first opening an earlier profile, 0.1.16 saves an encrypted copy before rebuilding project state from signed history. Leave room for a full copy. Earlier builds cannot open the updated database. See [upgrade and recovery](operations.md#upgrade-an-existing-node).

## Run and maintain

- [Installation, setup and recovery](operations.md)
- [Security boundaries and authority](security.md)
- [Verification results and repeatable tests](verification.md)
- [Third-party notices and model sources](THIRD_PARTY.md)
- [Standalone station sample](../examples/station/README.md)
- [Proposed v2 scope](v2-scope.md) for mobile peers, decentralized accounts, project discovery and contribution rewards

For an installed Mac bundle, the administrative client is inside the app.

```sh
KITHRAILD="$HOME/Applications/Kithrail.app/Contents/MacOS/kithraild"
"$KITHRAILD" doctor --verify
"$KITHRAILD" status
"$KITHRAILD" --help
```

Build from the repository root on the target platform using the [build instructions](operations.md#build-from-source). Build products and temporary profiles belong on the system drive outside this checkout. The desktop, daemon, model worker and guest appliance are versioned together.
