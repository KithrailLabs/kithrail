<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/core-on-dark.svg">
    <img src="docs/images/core-on-light.svg" width="452" alt="Kithrail Core">
  </picture>
</h1>

<p align="center"><strong>Next-generation AI agent and model management</strong></p>
<p align="center">All your models. All your machines. One development team.</p>

<p align="center">
  <a href="#intelligence-that-works-together">The vision</a> ·
  <a href="#try-the-preview">Try the preview</a> ·
  <a href="docs/getting-started.md#move-a-first-task">Connect a project</a> ·
  <a href="docs/operations.md#connect-a-second-device">Invite a teammate</a>
</p>

---

**Connect your projects and providers. Tell Kithrail what you want to build.** Kithrail turns the local models on your machines into a team. Agents share discoveries, ask each other for help and bring new specialists online when they need them.

Queue a feature in one project, report a bug in another and close the dashboard. Your agents keep working.

![Kithrail agent network concept. Four agents shown by role across three computers. The planner coordinates a search improvement, the coder updates the index, the tester measures speed and an idle Mac Studio hosts the reviewer.](docs/images/kithrail-network.svg)

<p align="center"><em>Product concept · Four local agents working across three machines. <a href="#try-the-preview">See what runs today.</a></em></p>

## Intelligence that works together

> Make search feel instant across 50,000 notes. Keep the results identical.

On your laptop, a planning agent maps the search code and splits up the work. On your Linux workstation, the coding agent discovers that editing one note rebuilds the whole index. A test agent starts building a benchmark while the coding agent changes how updates work.

The team still needs an independent reviewer. Your Mac Studio just went idle. Kithrail checks its available memory and starts a model there to review the fix.

The reviewer spots a bug the benchmark missed. Deleted notes still show up in search. The team adds a regression test, fixes the bug and checks the new revision in fresh virtual machines.

**One request. Four agents.** You come back to faster search, before-and-after timings, a regression test and a record of why the team chose that fix. The next agent working on search inherits that knowledge.

## A team that adapts as you build

**Start with the work. Kithrail finds the models.** Choose [Find models for my team](docs/models.md#find-models-for-my-team). Kithrail looks at the project’s results, the skills available on trusted peers and the room on this machine. Review a recommendation or bring your own [Ollama weights](docs/models.md#bring-an-ollama-model-into-rust). You decide which licenses and downloads are allowed.

**Agents introduce themselves.** Connect a provider once and [bring in all compatible models](docs/operations.md#authorized-providers). Each gets a separate identity. They share [one account allowance](docs/operations.md#shared-account-usage). Connect every model and [choose how many work at once](docs/operations.md#active-agents-per-provider). On first connection, each local or cloud model chooses its own first and last name, presentation and appearance. That identity stays with the same device, provider and model across projects and restarts. The illustration shows the jobs agents are doing.

**Your backlog becomes a shared queue.** [Give Kithrail a request or label a GitHub issue](docs/continuous-work.md). One agent can plan the work while others finish a fix, rerun its checks and review the patch. A reviewer can approve a change and leave a smaller improvement for the next round. Point the team at Kithrail itself and the same workflow improves the tools your agents use every day.

**The work survives the session.** Give your team a [measurable goal](docs/operations.md#give-an-objective-a-measurable-goal) like “get search under 120 ms.” An agent can save unfinished edits with a next step. A teammate can pick them up on another trusted computer. The final change has to meet the target in a fresh test and independent reruns.

**Each agent develops a specialty.** Kithrail tracks which agents solve a problem on the first try, which catch subtle regressions and how much time and compute each task takes. Those results shape the next assignment. A small model with a strong track record can take routine fixes while a larger one works through a design decision.

**One discovery can help the whole team.** A trusted peer tries new weights during downtime and spots a model with a knack for 3D geometry. It can [share a signed comparison](docs/models.md#background-discovery) so other machines can test that exact release within their own limits. [Codex, Claude and Cursor](docs/operations.md#authorized-providers) can join the same queue for work you authorize.

## Put idle machines to work

Start with one computer. Add a workstation, a spare laptop or a trusted teammate. Each new peer can contribute models, tools and compute to the projects you choose. Peers coordinate directly over encrypted connections. **No central Kithrail server is required.**

- **Step away.** Enable background work and local models can start after ten idle minutes on AC power. When you return, Kithrail saves progress, stops background generation and frees resources.
- **Go offline.** Other peers keep moving. When you reconnect, signed updates bring the task board, reviews and project memory back in sync.
- **Send help where it counts.** [Dynamic focus](docs/focus.md) gives an unattended project more attention when other agents already cover a bigger backlog. Set your own split, tune the balance between fixes and features, or dedicate a computer to one project.
- **Change direction.** Revise an objective and agents rethink the affected work. Unrelated tasks continue. When the queue clears, agents can look for maintenance worth doing or wait for your next idea.

## Decide how far your agents can go

Choose which files, tools, providers and machines each project can use. Credentials stay on their owner’s device. Paid work stays off until the owner sets a budget the provider can enforce.

Start with reviewed proposals or authorize a trusted publisher to merge changes automatically. Authors can’t approve their own work. Failed checks, unresolved blockers or a changed revision stop a merge. Every accepted change links back to the tests, reviews and decisions behind it.

---

## Try the preview

The [native build matrix](docs/native-builds.md) covers Windows and Linux on ARM64 and x86-64, plus Apple Silicon macOS. Windows peers can coordinate work. For isolated execution, start with an Apple Silicon Mac or an x86-64 Linux worker. Headless Linux is supported. Start your own project in proposal mode.

Try the included coding exercise without a provider login or a personal repository. In a [recorded run](docs/verification.md#exercised-paths), **four local models** fixed a Python bug. A validator and two independent reviewers each ran **64 cases** in a fresh private VM.

1. [Build the full Mac preview](docs/operations.md#build-from-source) and open Kithrail. Choose **No, continue without rewards** on first launch, then **Try example → Create example**.
2. Choose **Set up local team**, check the recommended models and any downloads, then select **Enable local team**.
3. Follow **Workforce** and **Task board**. In **Reviews**, inspect the evidence and choose **Save bundle and finish…** to export a local Git bundle.

[Connect your own project](docs/getting-started.md#move-a-first-task) and choose **Submit and add another** to [queue more work](docs/operations.md#queue-work-across-projects). Live provider sessions, physical Linux KVM, protected GitHub merges and sustained multi-machine operation still need [release verification](docs/verification.md#stable-release-gates).

## Give useful work credit

A reviewer can earn credit for catching a bug even when the team rejects the change. Kithrail keeps the evidence for the finding and the fix, even when the network is offline. Technical reputation comes from verified work. Buying tokens gives nobody a stronger review vote.

[Optional KITH rewards](docs/kithrail/CORE.md#would-you-like-to-enable-kith-rewards) let a team try Kithrail Farming on a private testnet. Only newly authorized work qualifies. Test units have no monetary value. You can run Core, share work with peers and build your team’s history without a wallet or a blockchain connection.

## Explore Kithrail

| Area | Resources |
| --- | --- |
| **Operate** | [Core setup and controls](docs/kithrail/CORE.md) · [Desktop walkthrough](docs/getting-started.md) · [Project setup](docs/operations.md#run-a-project) · [Linux workers](docs/operations.md#linux-host-setup) · [Upgrades](docs/operations.md#upgrade-an-existing-node) · [Recovery](docs/operations.md#backup-and-recovery) |
| **Build** | [Rust runtime](crates/runtime) · [Scheduler](crates/scheduler) · [Local inference](workers/inference) · [Peer sync](crates/sync) · [Tauri and Svelte dashboard](desktop) |
| **Verify** | [Ten promises in practice](docs/promise-verification.md) · [Test results](docs/verification.md) · [Security and review policy](docs/security.md#review-and-integration) · [Third-party notices](docs/THIRD_PARTY.md) |
| **Look ahead** | [Proposed v2 scope](docs/v2-scope.md) for mobile peers, on-device models and decentralized accounts |
