# Verification record

This v1 preview includes historical results from earlier development builds. Reproduce the relevant checks on the revision you plan to deploy. A working workflow on one Mac and a Linux emulator does not establish production readiness on other computers. The tests below use temporary profiles, encrypted stores and disposable checkouts. No provider login, overage, live project commit or real GitHub merge is part of these checks.

Start with [the ten acceptance scenarios](promise-verification.md). Check [the native matrix](native-builds.md) for the exact architecture and [the release gates](#stable-release-gates) for the hardware, provider and long-running checks that remain separate.

## Team recommendations and background discovery

The runtime tests exercise a consent change, idle and power interruption, a transfer that survives a restart, cache cleanup, stale license approvals, reviewer disagreement and signed evidence delivery over loopback QUIC. A duplicate pull produces one report. The second device receives no weight file, download grant or local performance credit. Revoking the reporter removes the suggestion. Trusted peers outside the recent synchronization window stop counting toward current coverage.

The dashboard harness accepts `KITHRAIL_TEST_DISCOVERY=1`. It reads a real recommendation from a disposable local daemon, then uses a fixture for settings and reports. It checks exact publisher input, file ceilings, opt-in sharing, local license rendering and withdrawal without downloading weights. The separate CLI and packaging checks use these commands from the workspace root with a temporary Cargo target.

```sh
cargo test --locked -p kithrail-runtime --lib trials::
cargo test --locked -p kithraild model_trials
python3 -B -m unittest discover -s scripts -p test_model_packaging.py
```

The following optional tests contact the public Hugging Face Hub. Each can transfer up to 512 MiB of weights into a temporary folder. Set `KITHRAIL_TRIAL_WORKER` to an absolute path to the packaged restricted CPU-capable worker. No project or provider account is required.

```sh
cargo test --locked -p kithrail-inference --lib ollama::hub::tests::public_weight_sandbox -- --ignored --exact
cargo test --locked -p kithrail-runtime --lib trials::worker::tests::public_trial_retention_and_restart -- --ignored --exact
```

On Apple Silicon a public Qwen2.5 Coder 0.5B trial verified four sets of declared terms, ran the local formatter in the sandbox and scored 3/6 on the classification screen. That result would not qualify for retention. The restart test injects a separate deterministic passing comparison to exercise private cache promotion, recovery of the authorized binding and rejection of a changed notice. It preserves the actual measured score separately. Passing this exercise does not demonstrate coding, art or review quality.

## What is ready for a first project

The preview supports a local, supervised workflow on committed inputs. Use a test checkout, review the proposed patch and make the commit through your usual process. Keep credentials, paid execution and automatic publication disabled until you have qualified the intended accounts and repositories. The checks below identify where each v1 milestone currently stops.

| Milestone | Demonstrated | Still needed for sign-off |
| --- | --- | --- |
| M0 · Platform feasibility | Apple guests, hosted x86-64 KVM, emulated x86 Linux, local models and adapter protocol checks | Dedicated worker qualification and owner-authorized provider sessions |
| M1 · Organization | Peer enrollment, partitions, duplicate and reordered records, signed revocation, encrypted recovery | Exercise the target network and real peer identities |
| M2 · Isolated execution | Apple VM edits, private checks, controlled file export and crash cleanup | Repeat resource and isolation checks on the intended Linux host |
| M3 · Workforce | Four-model local team, onboarding, portraits and independent validation | Comparable authorized runs with Codex, Claude and Cursor |
| M4 · Coordination | Parallel planning and assignment, signed draft handoffs, corrections, numeric goals and dependency checks | Sustained broad objectives on more than one computer |
| M5 · Integration | Approval gates, local Git publication, interrupted merge recovery | Protected GitHub branches, real required checks and recovery of a partial publication |
| M6 · Resources | Simulated account limits, idle interruption and recovery, real storage pressure controls | Actual reset windows, provider reports and sustained heterogeneous load |
| M7 · Game pilot | Pinned source checks, Studio preview and a separate asset and code exercise | Full representative change and gameplay validation on a trusted x86-64 Linux peer |
| M8 · Stable distribution | Local preview builds, backups and deployment rehearsals | [Release gates](#stable-release-gates), including seven days on real machines |

## Exercised paths

### Preview 0.1.14

At `a8b6ada` a clean archive passed 448 Rust tests with 84 opt-in tests skipped. Svelte reported no errors or warnings. All 123 support-script tests passed separately. The [scheduler](../crates/scheduler/src/tests/history.rs) and [offline dashboard](../desktop/tests/dashboard.mjs) agreed on two close routine reviews. With two approvals and one disagreement, 1.999 of 2.999 fell short by one thousandth. At 2.000 of 3.000 the weight requirement was met exactly. The dashboard also distinguished a blocking finding, an incomplete panel and a high-risk vote. The browser used recorded examples. Only the Rust gate decides eligibility.

At `57c1b0c` a clean source archive passed 446 standard Rust tests. The Svelte check reported no errors or warnings. The standard suite skipped 84 opt-in tests. A separate selection of 24 runtime exercises passed in 1,195.02 seconds on the same Mac with private Linux guests. The selection included a lost merge reply, a correction and two more changes on the same enrollment, cross-project priority, interrupted model calls and resuming work after a sibling task changed the base. The hosted provider responses were fixtures. The 123 support-script tests also passed.

The guest run matched all 13 expected results in the executable Python and Rust review challenges, including incorrect implementations that exited successfully. This measures the check harness. See [review accuracy](#test-review-accuracy) for the separate model trials. During real local generation, a simulated return to the computer stopped dispatch in 519 ms and released the model, task and disk in 520 ms. A streamed review stopped in 103 ms and released its resources in 121 ms. The replacement reviewer started fresh and the interrupted worker recorded no vote.

On one Apple Silicon Mac, [simulated activity during generation](../crates/runtime/src/tests.rs) stopped dispatch in 385 ms and released the model, task and private disk in 410 ms. During a separate [streamed review](../crates/runtime/src/tests/volunteers.rs), the review stopped in 285 ms and resources were released in 302 ms. The interrupted reviewer recorded no partial vote. A replacement reran the checks independently and completed the review. Both tests used real local CPU workers and disposable Linux guests. These single runs met the two-second and ten-second targets under the observed load.

The [broad objective rehearsal](../scripts/verify_parallel.py) gave five local model identities on three loopback peers one paragraph about two routes and a combined passenger guide. The planner proposed three tasks. At 99.9 seconds both writers were working on different notices. The test interrupted one writer and later verified that exact attempt’s checkpoint. The other writer completed both sections. The guide waited for two approvals on each notice and then received three approvals of its own. All three documents were accepted by 356.1 seconds after submission. Reopening one notice invalidated only that notice and the guide. All three restarted peers still exported only the unaffected notice. This used four local model files on a single computer with no external accounts.

Repeating the exercise without the forced interruption produced two simultaneous writers at 99.9 seconds. Each finished a separate notice. All seven assessments approved, and all three documents were accepted by 374.2 seconds. The same reopen and export checks passed on all three peers after restart. The two timings are individual observations on one host.

The desktop connector reopened a temporary 0.1.13 profile from [the original public app](https://github.com/KithrailLabs/kithrail/commit/6ff7069da123edfeb06089571e3198827d5001be). It refused to switch while contributions were enabled. After a pause, removing the disposable key left the old daemon running. Restoring the key allowed the new build to open the same identity, paused and offline. This exercise used the test key file. Check operating-system credential access separately on a signed installation.

A [three-peer rolling upgrade](peer-trial.md#rehearse-a-rolling-upgrade) from 0.1.13 to 0.1.14 preserved all 12 decisions, including those written during the mixed-version interval. The older binary verified all three encrypted rollback copies. The peers exchanged six signed pause confirmations and six new confirmations after resuming and restarting. The signed operator policy advanced exactly once. This test used loopback on Apple Silicon.

In a second rehearsal, two temporary app bundles upgraded a paused profile with 72 decisions. The new daemon retained the device identity and all 72 decisions. A forced daemon exit during local inference stopped the restricted worker in 0.06 seconds on this Mac. A fresh daemon resumed from the recorded interruption and preserved the evidence.

In 16 loopback trials per build, median time for a peer to observe a signed revocation fell from 14.51 seconds to 0.14 seconds when it could request the updated policy as the owner left the old gossip topic. A lost connection can prompt a check. Only a verified policy can withdraw access. These are local observations with 125 ms polling. An offline device may retain previously disclosed material and stale policy until it reconnects.

The [account rehearsal](#shared-account-and-scheduled-reset) used a scripted App Server inside a networkless x86-64 Linux guest. Three simulated models returned first and last names and portraits in three calls. The second project reused all three identities after a restart. A usage denial held the next call until a scheduled reset and a new reading. The local call cap still held. No reset credit was redeemed. A second run lowered the provider limit from two to one during two active calls and verified the new limit after reopening.

The [restricted development workspace](continuous-work.md#connect-the-checkout-once) at [the scope correction](https://github.com/KithrailLabs/kithrail/commit/2d4223eac41059ab3c2181201d847d13e8862a3b) fetched 131 packages in 24,739,918 bytes. Its six crates passed 62 tests inside a networkless ARM Linux guest on Apple Silicon. The scheduling workspace fetched 63 packages in 16,622,040 bytes and passed 29 tests. The runtime preset fetched 579 packages in 141,977,171 bytes. Its 16-crate guest passed 351 tests, skipped 68 opt-in tests and retained 3,297 MiB of free disk space. Each preset reused its prepared registry without another download. The [peer comparison](peer-trial.md#compare-synchronization-costs) records synchronization costs separately.

After the change to membership refresh, all 64 repetitions of the headless enrollment test passed locally. The [42-project rehearsal](../scripts/verify_multiproject.py) synchronized 84 private decisions across three local devices and 15 restarts. A separate [large-history rehearsal](../scripts/verify_peer_restart.py) used three writers, 2,016 initial decisions each and six rounds of staggered crashes. All three restored profiles agreed on 6,084 decisions. The longest catch-up took 4.70 seconds. These are loopback observations.

The [Linux test appliance](../scripts/test_x86_boot.py) held the session service open for longer than the sensor deadline. In that emulated x86-64 environment the earlier node reported zero memory. The revised node kept the idle reading unknown, followed the guest’s 256, 384 and 224 MiB cgroup limits and verified the restored profile.

The [first hosted KVM trial](https://github.com/KithrailLabs/kithrail/actions/runs/50921340740/job/157190570037) used a single Firecracker 1.18.0 jail slot with an unprivileged client on x86-64 Linux. The two diagnostic boots took 651 and 642 ms. A third guest edited a private file without access to the host marker, host variable or external network. The slot left no jail behind. This initial run preceded the active interruption tests. The dedicated Linux worker and its game workload require separate qualification.

The [expanded hosted KVM trial](https://github.com/KithrailLabs/kithrail/actions/runs/50929818184/job/157219039459) repeated two 665 ms diagnostic boots and an isolated edit. The guest service reclaimed its only slot after cancellation and again after losing its controller. A fresh guest reused the slot. The seven executable review cases and the five-peer search correction both passed using the small script image. The tests checked for an empty jail directory and an available slot after every group. These checks used synthetic inputs and scripted provider responses on a single hosted x86-64 Linux machine.

The [hosted display and source test](https://github.com/KithrailLabs/kithrail/actions/runs/50937052805/job/157243493050) on Linux x86-64 booted two guests in 1,180 and 1,172 ms. Two fresh guests each read the same five files (524,364 bytes) from a 634-file immutable layer. The isolated software display captured two 1,024 × 640 images. Both had the required pixels, including a scene that drew its second color after startup. The broker rejected a file planted at the capture path and withheld an image when the program exited without reporting scene readiness. The fixture uses an X11 window. The game still needs its own rendered acceptance checks.

[All five hosted jobs](https://github.com/KithrailLabs/kithrail/actions/runs/50937052805) passed at `55ac14d`. The [matrix guide](native-builds.md) lists which features each runner exercises. Both Windows builds cover peer coordination. Windows does not run a task guest in this preview.

During [a later Linux x86-64 enrollment](https://github.com/KithrailLabs/kithrail/actions/runs/50950549536/job/157288574503), project metadata synchronized but the daemon failed to report hardware within 25 seconds. Platform inspection now works before a sensor responds. Team sizing still needs fresh memory data, and stale readings stop dispatch. The monitor reads known temperature sensors each cycle and refreshes the device list every 30 seconds. A separate regression deliberately stalls the worker, discards the late reply and requires a new sample before recovery.

[The five-runner repeat](https://github.com/KithrailLabs/kithrail/actions/runs/50954429322) passed at `93f2b34`. The [Linux x86-64 job](https://github.com/KithrailLabs/kithrail/actions/runs/50954429322/job/157301552226) measured three samples at 0.832, 0.469 and 0.424 ms. The headless test checked actual processor and memory readings. The runner also booted private Firecracker guests, interrupted a running check and recovered its only jail slot after loss of the controller.

[The timeout recurred](https://github.com/KithrailLabs/kithrail/actions/runs/50958617842/job/157315338885) at `6ad6165`. Fixed probe labels identified temperature discovery and sensor refresh. The [temperature worker](../crates/inference/src/monitor/thermal.rs) now runs independently of CPU, memory and session polling. Tests cover a stalled driver, an expired reading, an unavailable sensor after successful detection, an empty inventory, shutdown and a running local benchmark.

One [three-peer loopback rehearsal](peer-trial.md#what-a-pass-means) used three temporary profiles, 24 decisions per writer and two forced restarts per peer. All three restored the same 72 decisions from separate backups. The slowest restart took 1.43 seconds. The offline verifier accepted the matching executable. Supplying a different 0.1.14 daemon failed the comparison, even with unchanged participant logs.

In a local comparison on one Apple Silicon Mac, all 31 direct power samples agreed with the system report. The median sampling time was 0.041 ms through IOKit and 13.24 ms through the previous command. For a check on another Mac, keep its power source steady and run `cargo test --locked -p kithrail-inference --lib -- --ignored --exact monitor::tests::compare_mac_power_samples --nocapture`. A separate unit test treats an unknown power reading conservatively.

The [1,000-query exercise](../crates/runtime/src/tests/search.rs) verified the [usage report](models.md#compare-outcomes-with-usage) through a dispute. A failed guest rerun prevented a prompt. A witness confirmed the error, a challenge suspended the credit and an independent resolution restored it. The credited rejection never counted as a model judgment. The corrected proposal met the ordering and timing criteria with two independent approvals. The test deliberately slows the baseline and uses scripted replies.

[All five jobs](https://github.com/KithrailLabs/kithrail/actions/runs/50961859335) passed after the thermal worker change at `c8c12c6`. The [Linux x86-64 KVM job](https://github.com/KithrailLabs/kithrail/actions/runs/50961859335/job/157325968500) checked for a free jail slot and an empty workspace six times. Those checks took 19 to 36 ms.

The [virtual LAN rehearsal](peer-trial.md#interrupt-a-private-ethernet-segment) ran three Linux guests on one Apple Silicon Mac with QEMU 10.2.1. A private Ethernet switch dropped traffic to and from each guest in turn. The disconnected guest wrote a decision, restarted and kept its identity. The connected pair worked independently. The peers compared every decision after recovery. A final outage tested revocation on one project and continued access on another.

| Linux guests | Outages before revocation | Restarts including revocation | Decisions across the two projects | Median recovery | 95th percentile | Slowest recovery | Revocation after reconnection |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Three ARM64 | 768 | 769 | 2,306 and 3 | 1.118 s | 1.169 s | 4.852 s | 0.310 s |
| Two ARM64 and one emulated x86-64 | 48 | 49 | 146 and 3 | 1.043 s | 1.672 s | 1.791 s | 0.606 s |

The switch dropped 16,710 incoming frames and 14,734 outgoing frames in the ARM64 run. The mixed run dropped 947 incoming and 838 outgoing frames. It checked that the revoked peer's previous pairing ticket, read request and write request failed specifically for lack of a grant. The first round includes a signed pause. The revocation time is measured separately. The physical host, CPU and storage are shared. These times do not predict recovery over the public internet.

The optional cable test changes the virtual network link itself. One early run stalled after 35 disconnects. A 96-round repeat passed. After adding a carrier check, a later run stopped when Linux missed a virtual cable change. The cause of the first timeout remains unknown. A subsequent 384-round run observed every link change, preserved 1,154 decisions in the primary project and three in the second, and recovered after 385 daemon restarts. Median convergence after reconnection was 0.883 seconds, the 95th percentile was 1.096 seconds and the maximum was 5.858 seconds. Revocation reached the disconnected peer 1.052 seconds after reconnecting. A longer cable test again stopped when Linux did not observe a disconnect after 186 rounds.

The [broad objective test](../scripts/verify_parallel.py) used local CPU models on three loopback peers with private Linux workspaces. A model planned two independent notices and a combined guide. Two writers started in parallel. After one was interrupted, the remaining writer finished all three documents. The three candidates received seven independent assessments and seven approvals in total. Reopening an upstream notice invalidated the dependent guide without charging that guide with another regression. No provider accounts were connected.

The [local review test](models.md#check-a-local-benchmark) used the same seven small Python changes for three CPU models. The table records one run per model. Each model saw a passing test summary, including for the four defective changes. A missing or invalid answer counts as incorrect. None of these ratings grants approval authority.

| Local model | Correct out of 7 | Defects approved out of 4 | Generated tokens |
| --- | ---: | ---: | ---: |
| Qwen3 1.7B Q8 | 3 | 4 | 808 |
| Qwen2.5 Coder 1.5B Q4 | 4 | 2 | 1,195 |
| Qwen3 4B Q4 | 3 | 3 | 693 |

The independent [executable comparison](../crates/runtime/src/tests.rs) ran those seven expressions inside a private Linux guest. Every process returned zero and printed a success message. Comparing the actual outputs against protected examples caught all four defects, including the missing condition and two boundary errors, and accepted all three correct expressions. This result applies to the examples covered by the checks. It cannot establish general review accuracy.

### Mixed teams in 0.1.12

The [three-peer test](../crates/runtime/src/tests/mixed.rs) exercised the [continuous queue](continuous-work.md) with scripted Codex, Claude, Cursor and local replies. The first planner used two calls for an introduction and an issue plan. With its entire metered allowance still reserved, it could take no more work. Another planner became eligible after a fresh included-usage reading and handled the next direct request. A failed edit went back for correction. The issue, one suggested follow-up and a direct request landed in order, with six independent approvals. All three peers agreed after a lost merge reply. The trial took 211 seconds on one Mac.

The peers used encrypted stores, private Linux guests and a disposable Git remote. Usage readings, provider responses and issue data were fixtures. No personal account or live GitHub repository participated. A successful test with fixtures cannot establish service access or billing terms for a particular account. Use the [paused provider trial](getting-started.md#try-providers-together-before-opening-a-repository) to check your intended assignments before connecting a checkout.

In this build, 315 standard Rust tests passed outside the desktop workspace. The Mac desktop passed nine tests and a separate upgrade from a paused 0.1.11 daemon. All 78 script tests passed. The offline provider suite ran 33 tests, including an installed Codex App Server connected to a loopback fixture, simulated Claude streams and a sandboxed Cursor SDK startup. Browser checks used a temporary daemon and simulated the native prompts and GitHub responses.

With three models on an emulated x86-64 Linux node, a simulated subscription reached 100% and recovered after a fresh reading. The three introductions used three calls. Reassignment to a paused second project after restart used no additional calls. In a separate test, a cap of two concurrent agents was lowered to one. Both active agents finished before the third started.

A [compact context test](../crates/runtime/src/prompts/compact.rs) reduced one synthetic source request from 1,154 to 700 bytes. The test checks that the original request, policy scope, staged changes, findings and reproduction evidence survive. This measures one JSON input before tokenization. It cannot predict percentage savings on a subscription.

### Continuous work

In 0.1.11 the main Rust workspace passed 291 default tests outside the desktop. The desktop passed both standard tests on macOS, plus an opt-in upgrade from a paused 0.1.10 node. The script suite passed 76 tests. Headless dashboard tests covered checkout consent, issue sources, publication readiness, uncommitted edits, resource controls and restart. The Mac and an emulated x86-64 Linux peer agreed on 36 decisions after 12 rounds, 24 restarts, 144 dropped packets and a 100-second clock offset. The slowest measured recovery took 1.64 seconds. This checks the protocol with two builds on one machine.

A failed trial on an intermediate build exposed two problems. A one-file edit omitted the issue's example, and generation continued after the guest expired. One-file edits now receive a bounded, untrusted reference. Two 12-second guest trials confirmed that a stalled provider stopped on guest expiry. The synthetic account released the unused reservation before dispatch and retained the unresolved charge after dispatch. The expired guest could not start another request. A separate restart test caught a lost provider pause during a large edit. After that fix, the new worker could recover the staged change, a genuine guest expiry still counted toward the attempt limit and simulated user activity stopped dispatch in 492 ms. The model, task and private disk were released in 493 ms in that run.

A 0.1.10 endurance run completed 29 development rounds and 58 independent approvals before a lost peer connection interrupted pairing for round 30. Version 0.1.11 coalesces notifications by project, limits background pulls to two per destination, and can reconnect once after a transient busy response during inventory. A [36-project run](peer-trial.md#check-many-projects-on-the-same-computers) with three local daemons and six forced restarts converged on 72 decisions within 2.07 seconds of the last write. A second run at the harness limit of 90 projects reconciled 180 decisions after 24 restarts. The final burst converged in 6.74 seconds. Separate tests exercise the retry limit, policy changes, denied requests and interrupted artifacts.

An anonymous read of the public Kithrail issue feed returned zero open entries. Test fixtures supply issues for the admission, correction and publication exercises. No public repository is changed by those tests.

Four local CPU models worked from a remote-free copy of a pinned source snapshot. A test issue entered the signed queue. The author added a thread-budget regression test. A validator and two independent reviewers each reproduced the result in a fresh Linux guest, including all four seeded faults. A temporary Git publisher merged once, lost the reply, then reconciled the receipt on all three peers. The run took 1,350 seconds including CPU and memory pauses. After fixing the issue context and guest cancellation, a repeat on a pinned 0.1.11 source snapshot passed the first draft, three independent executions and two approvals, and recovered the same lost-reply scenario in 882 seconds. Both runs left the source checkout unchanged. The timings include different system loads. These trials cover one scoped task on a single Mac with loopback peers.

A separate three-peer test uses scripted model responses to exercise the [continuous workflow](continuous-work.md) repeatedly. A bad first change failed validation. Its correction passed independent review, landed once and survived a lost merge reply. The reviewer’s nonblocking suggestion then became a single verified task. The next direct request kept both earlier changes. All three peers agreed on three successive Git revisions with no outstanding import or repeated suggestion. This run took 406 seconds on one Mac using a disposable Git remote. It exercises the decision and recovery logic without depending on a model to propose a particular suggestion.

The **Develop Kithrail** preset fetched 134 packages (24,868,633 bytes) and passed its five-crate check in 52 seconds. The **Develop runtime** preset ran 14 Rust crates from a pinned 0.1.11 source snapshot inside a private ARM Linux guest. Preparation fetched 578 packages (134,828,514 bytes) against the lockfile. Offline Cargo ran 271 passing tests, with 58 opt-in tests ignored and no failures. The guest had 3,405 MiB free after the run. The check took 221 seconds including preparation. This preset covers the orchestration runtime and its dependencies. It excludes the desktop and heavy inference worker.

### 0.1.10 release checks

In the 0.1.10 preview on Apple Silicon, **276 default Rust tests** passed with **52 opt-in tests** skipped in the default run. The desktop is checked separately. The source dashboard passed the Svelte type check and production build. Seventy-five Python tests passed, including checks for secret-like text in Git history. These results describe the source preview. Hardware and live-service requirements below remain open.

| Workflow | Observed result | Limits of this check |
| --- | --- | --- |
| [Measured objective](#persistent-work-and-measured-results) | Four local CPU models planned and reviewed a script change. Validation and two independent reruns measured 14 bytes against a 32-byte maximum. The exported proposal was 14 bytes. | Disposable Git project, one Mac, three private guest checks. The original checkout stayed untouched. |
| [Persistent work](operations.md#continue-work-across-sessions) | Four peers resumed a draft after a restart, retained an accepted change to a conflicting file and corrected an over-limit result from 150 to 110. The two contributing agents could not approve their own change. | Scripted replies, real isolated checks and four encrypted profiles on one computer. The local test recorded a verified commit. |
| [Agent limits](operations.md#active-agents-per-provider) | Three models on a Linux node with four job slots peaked at two active agents. Both finished after the limit dropped to one. The third started after both finished. All profiles and the new limit persisted across restart. The CLI also rejected out-of-range values and stale settings. | A [networkless Linux test](#shared-account-and-scheduled-reset) used simulated provider calls. No shared credentials or external requests. |
| [Concurrent CPU agents](operations.md#active-agents-per-provider) | Four local models shared two agent slots on a ten-core Mac. With four threads per model, CPU pressure interrupted two attempts and the trial took 140.9 seconds. With three threads per model, two runs took 106.0 and 104.5 seconds with no interruptions. Both peaked at two active models and reused all four profiles in a second project after restart without another call. | One idle Mac on AC power, three device slots, 85% CPU threshold. Times include setup and restart. Results vary with the host and its other workloads. |
| [Busy workers](operations.md#active-agents-per-provider) | A three-project trial used a three-job limit and two local agent slots. The local daemon retained seven completed requests and 14 approvals through a forced restart. Two objectives stayed paused and one waited for a reviewer. | With 1,024 MiB guests, only introductions overlapped with other model calls. A separate run with 512 MiB guests saw concurrent writing and review. The runs took 890 and 1,154 seconds respectively. Both used four CPU models on one Mac. Different assignments and interruptions prevent a direct speed comparison. |
| [Scheduled reset](#shared-account-and-scheduled-reset) | After a 100% usage report, a second agent waited for included access. With two local calls used, a background read showed 27% usage without a third call. The third required a local cap increase. The three calls reported 78 tokens in total, including repeated progress reports counted only once. | A synthetic subscription, two projects and a restarted daemon. No reset credits consumed. |
| [Provider setup](operations.md#authorized-providers) | An offline dashboard test assigned three eligible models, skipped a disabled model and checked the individual model option. The same screen enforced a single call limit and separate metered authorization. It showed both reported usage windows and flagged a request with missing token counts. | Simulated Codex, Claude and Cursor accounts. No provider login, credit redemption or payment. |
| [Local team coverage](getting-started.md) | With two project policies on one machine, the same set of models produced different counts for planning, implementation and independent review. Tests also exercised directed work, license changes, allowance limits and switching focus. | A role count describes eligibility on this machine. Hardware, task requirements, current activity and peer availability can change the result. |
| [GitHub publication](operations.md#repository-publication) | A local HTTP fixture changed the repository from private to public after the publisher read the tree. The publisher stopped before uploading the first blob. Another visibility change after successful checks prevented a merge. Tests also rejected renamed, disabled, archived and unrecognized destinations. | Simulated GitHub responses. A visibility change can still occur between an inspection and a write. Live publication and the protected-branch trial remain separate sign-off steps. |
| [Release discovery](operations.md) | The preview queried the public repository without a login or local profile and reported no stable release. Tests rejected a repository identity change, links to unrelated release pages, drafts, prereleases and malformed tags. | This manual check reads metadata only. It cannot download or install an update. |
| [Self-project recovery](../scripts/verify_local_team.py) | Four CPU models worked on a disposable checkout of a pinned source snapshot. A reviewer resumed its own successful reruns after two CPU interruptions. It was still generating at 638 seconds and finished within the extended deadline. Both reviewers approved. A fourth VM caught all four deliberate regressions from the committed test. | Roughly 21 minutes on one Mac using the [supplied objective](../examples/kithrail-regression.txt). Only a disposable repository received a commit. The adoption check refused uncommitted changes and a moved branch. |
| [Project focus](focus.md) | With 20 waiting items and three active workers on one project, and ten items and no workers on the other, the scheduler assigned 200 of 300 new starts to the uncovered queue. A fixed 3 to 1 split produced 75% and 25%. Two guest trials exercised priority, independent review and switching modes. | Local scheduling and simulated peer coverage. Work still needs eligible agents. |
| [Model licenses and Ollama](models.md) | A separately downloaded Qwen3 0.6B Q4_K_M GGUF passed manifest, license and full weight checks. A local four-model trial used it to plan and write a document. Two independent reviewers approved it. The same result and identities survived a forced restart. Elapsed time was 440.4 seconds. | One Apple Silicon CPU run, no provider accounts or charges. A document task does not qualify the model for all coding work. |
| Guided setup | In disposable projects the dashboard rejected a moved branch, preserved an uncommitted edit, offered three hosted services and removed one without creating an account or enabling compute. A private guest tested seven cases from three protected Kithrail files. The regression fixture detected the expected missing test. | The scheduler preview identified 63 locked packages and refused to download without approval. The checkout exercise does not write the source or upgrade the app. |
| Local build inputs | All five templates accepted compatible local checkout metadata. The private build rejected a wrong registry digest and verified 182 dependencies against reviewed commits. | Game registries and prepared project images are private. The public examples carry no project revisions. |

To repeat the [Ollama trial](../scripts/verify_ollama.py), first review a compatible non-catalog text model and its license, then supply the exact tag and weight digest. The local reviewer team must already be installed. Use the default idle rule or choose the explicit activity override on a dedicated test node.

```sh
python3 -B scripts/verify_ollama.py --binary "$BIN/kithraild" \
  --library "$LIBRARY" --tag "$TAG" --approved-sha256 "$REVIEWED_WEIGHT_SHA"
```

### Earlier previews

On Apple Silicon the 0.1.7 release build passed **214 default Rust tests** in 16 crates. The default run skips 49 opt-in tests. The Mac desktop passed two additional tests and an offline upgrade from 0.1.6. Clippy passed with warnings treated as errors across both builds. Svelte reported zero errors and zero warnings. All 57 Python tests passed.

In 0.1.6, separate runs passed 17 opt-in runtime tests, 11 guest tests and two CPU worker tests. These covered private execution, correction, merge recovery, lost gossip, interrupted validation, protected inputs, Godot rendering, pinned provenance and the self-project harness. Live providers, physical Linux and sustained multi-machine operation require separate qualification.

| Area | Evidence | Scope |
| --- | --- | --- |
| Installation checks | Two successive Apple VMs each read and wrote only a random sample and passed the fixed loopback and cleanup checks. A dashboard run cancelled an earlier probe and repeated the pair without granting work permissions. | No project enrollment or model access. An independent isolation audit is still required. |
| File selection and host isolation | After the temporary controller stopped during validation, the replacement guest ran under UID 1000 with only a loopback interface. A synthetic host environment variable, local profile paths, an unrelated project marker and a file committed outside the selected inputs were absent. The host markers kept their original contents. | A packaged 0.1.1 Apple VM and a disposable checkout. Repeat on each trusted Linux host. This is a smoke test. |
| Check output privacy | In the 0.1.5 Mac preview, the two fresh VMs booted in 5.74 and 5.89 seconds. A check returned success with the wrong text, and a second command was missing. Both failed their acceptance rules. A new objective drafted from the failure contained neither the random output marker nor the local draft key. | The expected text is part of the signed project. Results here cover local baseline diagnostics. Project evidence is shared by design. |
| Interrupted draft | A disposable daemon was killed during an actual streamed draft. The worker exited in 0.05 seconds on the earlier trial and 0.06 seconds on the repeat. In the repeat, interrupting the VM during a second check also released its bridge in 0.06 seconds. Only the first completed result survived. A new guest reran the checks. The next daemon marked the unfinished attempt as suspended, created a fresh attempt and reached review. A separate encrypted restore recovered the candidate with execution disabled. | The test used local Qwen3 0.6B, a single Mac and no external account. |
| Offline provisioning | The signed 639,446,688-byte Qwen3 0.6B file was rejected at 600 MiB and imported at 610 MiB without device enrollment. Unit checks cover swapped content, symbolic links, cancellation and cache reuse. | Local copy on the receiving device. |
| Automatic guest interruption in 0.1.2 and 0.1.3 | With no attached model, an enrolled validator waited on absent input data and on 0 and 599 seconds of inactivity. It dispatched at 600 seconds. On simulated activity it released a guest being prepared in 128 ms. A second test interrupted a six-second command in the second check of a Git proposal. Its job and private disk cleared in 15 ms. At the next quiet reading a fresh VM reran both checks, with no scratch marker from the interrupted run. Both reports verified. The dirty host file was unchanged. Version 0.1.3 took 112 ms during startup and 13 ms during the second check. Neither test used an attached provider. | Private Apple guests with synthetic activity samples. Timings start at receipt of the activity reading. They exclude sensor latency. In both tests the first run contributed no partial approval and recovery reused the original attempt. |
| Active model in 0.1.2 and 0.1.3 | A simulated activity signal stopped dispatch during real local generation in 516 ms on 0.1.2 and 680 ms on 0.1.3. The model process, task and private disk were released after 539 ms and 702 ms respectively. | Apple Silicon. The clock starts at the test signal and excludes sensor latency. |
| Worker shutdown in 0.1.3 | The isolated CPU worker stopped and was reaped in 18 ms after cancellation. Another run closed the supervisor’s reader during generation and measured 14 ms until worker exit. | These timings start at the worker boundary. The full runtime interruption is measured separately. The 0.6B model passed the reasoning, code and tool probes and missed classification. |
| Activity resumed | With real CPU generation in progress, simulated user returns stopped dispatch in 43 and 46 ms in two runs. The model process, active task and temporary VM directory were gone after 65 and 70 ms respectively. The same runtime exercise covered cooperative handoff, independent corrections, a restarted edit and parallel updates to a moving base. | Two 0.1.1 test runs on an Apple Silicon Mac. The test injects a change in idle time. Repeat with real input devices, native power events and sustained load. |
| Worker lifetime | Killing the disposable daemon during a 15-second VM check initially left a helper for over eight seconds. A supervised helper exited within 0.05 seconds in a repeat. Restart reclaimed the private disk, rejected the partial result and repeated the check on fresh storage. A sandboxed local model exited in 17 ms on loss of its output reader, with stdin still open. | Local Apple Silicon source build. These are measured examples. Verify the separate privileged jailer cleanup on KVM. |
| VM startup on the Mac | On the same expanded tools image, the complete two-guest installation check measured 20.74 seconds before the SHA-256 library update and 11.45 and 11.44 seconds afterwards. Both guest launches verify the complete image. | Local source build. Two repetitions on one Mac do not predict startup time on other devices. |
| Organization | Three local processes exchange signed records over iroh, pair through invitations, recover missing events and resume after interruptions. Duplicate, reordered and conflicting records, role changes and wrong keys have regression tests. | Independent profiles on one host. Internet NAT traversal and an external relay need a field trial. |
| Gossip unavailable in 0.1.2 | On loopback, neither peer joined a gossip topic. A contributor recovered the owner’s new signed decision and encrypted artifact, then learned of its own revocation. A separate test queued 100 updates during one interrupted transfer. The queue returned the new address once, after the other peer. | The test used a 120 ms inventory interval. The production interval is 15 seconds. Membership, transfer limits and content checks still apply. |
| Concurrent decisions in 0.1.3 | Two writers merged 16 rounds of overlapping decisions. The 129-note result, order, search results and subsequent parent links matched a complete causal replay. A separate three-writer test interrupted a partial history and injected forgery and conflicting signatures. All three devices agreed on the conflict and the accepted history. | Encrypted temporary stores. Unknown dependencies and invalid clocks still go through full replay. |
| Stalled peer in 0.1.3 | A test endpoint stopped after sending part of an inventory, page, record or notification reply. One fresh connection recovered each case, including a note committed before the reply stalled. The artifact arrived once. Continued progress, denial, revocation, a second stall and interruption of an artifact were tested separately. | Actual loopback QUIC streams. The fixture used a 250 ms inactivity threshold in place of the default five seconds. |
| [Repeated work](peer-trial.md) in 0.1.6 | In 29 rounds over 7 hours and 16 minutes, three local peers agreed on all 29 accepted objectives and their recorded decisions. The run included 58 reviews and seven daemon restarts per peer. The longest measured restart took 0.22 seconds. | Local models, private guests and loopback traffic on a single Mac. The workers reported 88,860 tokens across the run. Of 141 calls, 21 lacked token counts. |
| Repeated enrollment | Three local daemons accepted fresh sealed invitations in each of 29 rounds. All three independently confirmed matching history digests and the release of local grants after 87 forced restarts. The longest measured restart was 0.135 seconds. | 139 seconds on one Mac. All projects remained paused. This measures the endurance harness and enrollment only. |
| Reconnect after disruption | Three daemons exchanged 185 signed notes in 175 seconds, with 16 disruptions including five cold restarts of all three peers. They converged on the same paginated decision history, then restored an encrypted backup. The longest observed recovery was 0.45 seconds. | Loopback transport and temporary profiles. No external peers or providers. |
| Twenty-hour restart and upgrade test | Three 0.1.0 daemons preserved 2,364 signed decisions through 158 disruptions. The slowest measured catch-up was 1.51 seconds. The final profile sample totaled 36,297,377 bytes. The encrypted restore matched the original projection. | One Mac, 72,000.55 seconds. The service ran with no workers or accounts. Recovery timing starts after the affected processes restart. |
| Restoring the full history in 0.1.1 | A separate offline check of the same fixture walked every page. The original dashboard preview contained 64 notes. The content, IDs, evidence links and order of all 2,364 matched after upgrade and restart. A fresh recovery from each of the original backup, the automatic pre-upgrade database copy and a new backup also matched, with contributions disabled. | The old application checked the pre-upgrade copy using the synthetic device key. A separate 0.1.0 application trial generated a real local draft and added 72 notes. All 73 decisions and the original evidence survived upgrade, relocation and restart, and a separate backup restore. |
| Offline observer | The emulated Linux observer received the assignment and then disconnected. Four Mac workers reached approval. After restart and reconnection, Linux recovered the approved candidate, matching evidence and decisions, then saw the same adopted revision. The workflow took 337 seconds. | Three disruption rounds with the Linux clock 90 seconds behind, nine decisions, six restarts and 361 dropped packets across the full test. The observer had no execution grant. |
| Peer clock difference in 0.1.1 | A native Mac profile and an emulated x86-64 Linux profile exchanged a signed example and synced 72 decisions despite 24 partitions, 48 restarts, a 90-second clock offset and 277 dropped datagrams. The longest observed synchronization after reconnect was 1.71 seconds. Revocation blocked later access. | A local test bridge carried the traffic. Both installations used disposable identities and the Linux guest had no external network. |
| Eleven-hour restart test | Three temporary profiles preserved 1,689 decisions through 154 disruptions, including 51 restarts of the entire group. The slowest observed catch-up after restarting took 1.03 seconds. The encrypted restore matched the projected state and decision history. The final pre-backup sample was 27,033,049 bytes across profiles. | Single Mac with a 23-second write interval. Catch-up excludes stopping and starting the daemons. This exercise uses a development build and checks state recovery separately from model execution. |
| Three concurrent writers | Three 0.1.0 processes on one Mac each wrote 2,016 signed decisions in 24,192 seconds. All three verified all writers and restored matching histories after 168 restarts each. The slowest restart took 3.59 seconds including simulated downtime. The largest sampled profile used 60,734,989 bytes including backup and restore. | Local accelerated rehearsal with a 12-second interval and a restart every 12 writes. This covers the default decision volume. The required seven-day duration and physical network remain untested. |
| Three writers under frequent restarts in 0.1.5 | Three peers each wrote 2,016 signed decisions over 33 minutes and 36 seconds. Each restarted 168 times. All three restored the same 6,048 decisions and verified every writer. The longest restart took 2.02 seconds and final synchronization took at most 5.08 seconds. | The [offline verifier](../scripts/verify_team_results.py) checked the receipts from three profiles on one Mac. This run exercised synchronization and recovery without inference. |
| Eight concurrent writers | Eight profiles on one Mac wrote 756 signed decisions each in 7,560 seconds. After 21 restarts per writer all eight restored and verified the same 6,048 decisions and writer receipts. The longest measured restart took 3.18 seconds. The longest final synchronization took 0.22 seconds and the largest sampled profile reached 122,588,139 bytes including backup and restore. | The offline log checker confirmed consistent local results. Transport warnings appeared during disconnects. These processes share one physical host and a loopback network. |
| Scale and steering | A project with 1,024 signed tasks and 38,717,440 bytes of criteria returned a 757,373-byte overview in 109 ms. Detail requests returned the full criteria. After steering, a stale edit was rejected. A forced restart recovered 1,026 tasks in 0.32 s, including the 16 superseded tasks, both sets of criteria and the new dependency. | One Apple Silicon run of the 0.1.1 daemon. Recovery timing includes daemon startup and the first overview. |
| Privacy and recovery | Tests check an unrelated project stays absent, direct messages are readable by the two endpoints, search excludes private content, tampering fails, verified backup restores the projection and clears execution grants. | Fixture keys only. Test keyrings and backups again on each deployment. |
| Missing guest helper | Removing the private copy of the helper stopped dispatch before a manual check could create a job. Restoring it let the same daemon run the baseline. The fixture returned a pass and an intentional exit 19, and retained the uncommitted edit. | One Apple Silicon host. |
| Apple Silicon | An entitled Virtualization.framework helper boots private ARM Linux guests. Tests exercise disk reservations, scoped files, builds, no host mounts or external network, guest checks, interruption and cleanup. | The guests are real. Local review agents on the same device share an administrator. |
| Linux x86-64 | Cross-built daemon, guest and CPU model worker run in emulated Linux. The upstream jailer was exercised with a test payload and transport to inspect privilege separation and recovery. Bubblewrap isolated the real Qwen worker. The GTK 3 and WebKitGTK 4.1 desktop ran in a Debian graphical session under Xvfb and left the daemon responding after closing. | QEMU software emulation. Native KVM, production Firecracker guest boot, systemd deployment, real desktop keyrings and CUDA still require a Linux host. |
| Linux dashboard in 0.1.7 | The x86-64 Tauri binary connected to its 0.1.7 daemon in an isolated Xvfb session with GTK 3 and WebKitGTK 4.1. It repeated the check with no system indicator library, reported the missing tray and kept controls available in the dashboard. Both runs left the offline daemon responding after the dashboard exited. | Debian libraries under emulation. The executable required glibc symbols through 2.34. The fixture lacked the desktop accessibility bus. Accessibility on a full desktop remains untested. |
| Linux model memory | The emulated CPU worker passed Bubblewrap isolation. The Qwen3 0.6B benchmark on the 0.1.1 Linux worker reported 912 MiB peak usage. Two prior runs reported 910 and 1,503 MiB. In all three runs the model passed reasoning, Rust and tool selection and missed the domain classification prompt. | Four questions and one model. The benchmark checks worker execution. Simulated CPU timings do not predict native throughput. |
| Linux service memory | A daemon in an isolated Linux guest followed a parent slice’s live high limit of 256 MiB, the leaf’s 384 MiB ceiling when the parent limit was removed and a new 224 MiB parent threshold. A new profile restored the identity and still saw the 224 MiB limit. | Real cgroups v2 under x86 emulation. Separate unit and browser checks simulate memory stalls and missing readings. |
| Mac package in 0.1.5 | The signed package checked all four model files and confirmed a live, hidden, unfocused dashboard. The offline guest probe took 11.80 seconds for two boots and cleanup. A separate upgrade from 0.1.4 retained 72 decisions after upgrading, relocating the VM helpers, restarting and restoring from backup. | Local signing on Apple Silicon, disposable device keys and no personal project or commercial provider. |
| Linux worker transfer in 0.1.5 | The archive contained 205 files. The Mac app exported the same 1,832,892,003 bytes and refused to overwrite the destination. SHA-256 matched `08662063075828c66ba4a5eb4b8b5865e5fc6b80e16f8bc385cd963afcf42a93`. The exported manifest matched the tested x86-64 guest. | The two Linux desktop rehearsals used the matching binaries under emulation before packaging. |
| Exported Linux worker | The Mac preview exported a 1,832,239,684-byte archive. All 177 installed files matched the manifest. The exported guest booted, the host helper passed the upstream jailer fixture and the Linux daemon restored an encrypted test profile under QEMU. | No network or real KVM device in this test. |
| Local reviewer calibration | Seven challenges took 139 seconds with Qwen3 1.7B and matched the standalone CPU test. The local result survived restart. The run issued no project votes, changed no signed records and made no allowance charges. A classifier without a review grant was refused. | The model wrongly approved four flawed samples. A browser fixture showed the misses and rendered markup as plain text. |
| Ten objectives across three projects in 0.1.4 | With one free slot, 0.1.3 selected a new plan ahead of a ready critical task. With the same workload, 0.1.4 selected implementation, then validation. When the only agent was ineligible to review its own work, the node planned the human-directed request in another project. Seven lower-priority proposals remained queued and a paused critical project stayed untouched. | [Regression test](../crates/runtime/src/tests/backlog.rs) using three real private guests, temporary projects, a scripted provider and no live service. It measures the next three choices. |
| Continuous intake in 0.1.5 | In [the ten-objective trial](../scripts/verify_backlog.py) two requests arrived during implementation. The four-model local team completed all seven eligible notices on the first attempt with 14 independent approvals, no duplicate attempts and 15,351 reported tokens on the active project. One task waited for a reviewer and two stayed paused. All three project states and the evidence matched after a forced restart. Elapsed time was 1,021.66 seconds. | One slot, one Mac, offline, no provider account or Git checkout. Reviewers shared the host. The verifier checked the train, station order, other route names, numeric additions, authorship, votes, citations and scope proofs. This measures a narrow drafting workload. |
| Local draft correction in 0.1.5 | In four isolated cases a scripted local worker returned a malformed draft, ran out of turns, failed twice or stopped. Only the malformed output got a second turn when the limit allowed it. The recovered proposal accounted for 120 input and 46 output tokens from both turns and had no approvals or completed checks. | [Retry test](../crates/runtime/src/tests/backlog.rs) with temporary identities. A smaller response can still contain incorrect claims. |
| Scheduling history | Prior to the fix, four regression tests failed. A revision or policy update erased a prior rejection from performance counts, parallel submissions could reduce first-pass counts by clock order alone and related models lacked review outcomes. Tests now preserve recorded failures, exclude incomplete work and recalculate author and reviewer history after reopening. Bids for 25 tasks in two domains matched single-task scoring for both exploitation and exploration. | Synthetic history projections. Previous results inform estimates only. Authorization, retries and integration still use the current policy and inputs. |
| Automatic job reservations | The scheduler denied a second VM against the same stale memory and disk reading. It accepted an exact fit after allocation, released a hold once on duplicate cleanup and applied a new lower reading immediately. A dashboard check displayed both limits at two window widths. | Deterministic allocation tests and a browser fixture. |
| Project requirements | The browser opened a project requiring another architecture, 65,536 MiB of disk, 32,768 MiB of transfers and an unavailable tool. The setup form displayed the unmet limits, blocked the local team and retained planning. It opened the correct device-wide settings and the original limits hash stayed unchanged. | Local browser and daemon using an encrypted test profile. |
| Encrypted upgrade copy | The 0.1.0 daemon verified a copy produced automatically by 0.1.1 before migration. The upgraded profile kept its project, device identity and controls. A second startup produced no duplicate. Recovery cleared local grants. Storage tests confirmed committed journal entries survive backup and an earlier schema can be read from a single encrypted file. | Test-only profiles and keys. Keep a separate backup and recovery key. |
| Package relocation | A paused 0.1.0 test profile with a configured guest opened under a new installation. The 0.1.1 daemon rejected a stale change ID and a VM test before confirmation. It verified and switched the paths, stayed paused after restart and separately restored the encrypted backup. | Offline Mac fixture. This first run had no configured model. |
| Sharing scope | Inspected 65 committed files over two pages. An invitation invalidated the preview and a stale archive could not be committed. Filtering to one matching file preserved the full inventory. The saved encrypted snapshot matched the allowed bytes. A removal invalidated the second preview. | Disposable repository and local identities. A separate dashboard test filtered a two-file checkout and saved both pinned files. |
| Sharing and recovery | A private 80 MiB checkout with 80 permitted files exceeded an 80 MiB cache after encryption. A cancellation and a forced daemon loss at 8 MiB left no visible snapshot or charged quota. Retry stored 83,906,005 bytes once. | Uncommitted edits and excluded inputs stayed out. The storage quota counts ciphertext. |
| Contributor inspection | With its clock 90 seconds ahead, the emulated Linux contributor searched the encrypted example before and after 24 outages and 48 restarts with compute disabled. Both nodes agreed on 72 decisions despite 272 dropped packets. The slowest recovery was 1.82 s. The daemon refused further source search after revocation. | Temporary profiles and a private channel on one Mac. Revocation cannot erase prior disclosures. |
| Text patches | Git applied all 72 small Rust-rendered patch cases to an isolated index. Blob IDs and filenames matched exactly, including empty files, Unicode, line-ending variants and separated hunks. | Binary and oversized comparisons still use Git. |
| Mac and emulated Linux | Independent daemons agreed on the signed example and its encrypted files. With the test Linux clock 90 seconds behind, 24 partitions dropped 286 datagrams. All 72 decisions matched across 48 process restarts. The slowest post-reconnect recovery was 1.65 seconds. Revocation blocked an old ticket and a later private decision. | QUIC over a local test channel. A separate run used a clock 90 seconds ahead. No physical network, relay or KVM involved. |
| Read-only Linux contributor | The Apple Silicon node completed a proposal in 623 seconds with four real local models. Across a partition dropping 666 datagrams, the Linux peer recovered the same patch, all three passing guest reports and the accepted revision. It ran zero jobs. After removal, its daemon denied source search and patch access. | QEMU and a private transport. An administrator can keep anything previously disclosed. The Git check used a disposable local project. |
| Development toolchain | The new ARM image compiled a C11 library and a separate program, linked them through a static archive and returned 63. The same guest passed the Python loopback check, a Git index check and an offline Rust test. | GCC 15.2.0 on Alpine, ARM64. The Linux game image uses Debian’s compiler. |
| Scheduler dashboard | The private dashboard rejected a baseline with no registry. It then confirmed the 63-package selection, installed it within the approved cap, showed a passing scheduler test in the local preview and removed both the baseline and cache on withdrawal. | The test used the real daemon and Apple VM. Browser tests substitute local transport and file dialogs. |
| Scheduler workspace | The [scoped project](../examples/kithrail-scheduler.json) prepared 63 packages using 16,619,731 bytes of public index data and archives. Preparing again with zero bytes allowed succeeded from cache. All six pinned tests passed offline in the C-enabled ARM guest. Removing the layer cleared the private cache and left project history unchanged. | The guest uses the two selected crates and checks its reduced lock against the original. It does not build the desktop or the whole workspace. |
| Built-in self-project | In the test dashboard the proposal template reproduced the missing test in an isolated guest. The objective shortcut filled the complete starter without saving it until submission. The daemon received one objective and stopped offering the shortcut. | No worker access, checkout changes or publishing grants. The separate read-only template passed all five tests. |
| Self-project on the pinned commit | A four-model CPU team reproduced the missing test on the initial development commit, planned one routine task and created only `crates/providers/tests/thread_budget.rs`. The validator and two separate model reviewers each verified the unmodified implementation and caught rounding down, early and late expiry and delayed activation. The reviewers approved. Git verified that the proposed patch applies. | About nine minutes on one Mac with three checking VMs. This used the [explicit objective and starter](../examples/kithrail-regression.txt) and automatic planning. The test runner discarded its temporary clone and candidate. The actual source and installed binaries were not updated by the proposal. |
| Self-project adoption | A fresh four-model run on the pinned base proposed one test. The validator and two reviewers each detected all four changes. The daemon refused to reconcile an uncommitted patch and rejected a stale confirmation after the branch advanced to a second commit with the same tree. A fresh inspection completed the task. A fourth private guest reproduced the four detections on the adopted revision. | About nine minutes. The driver committed only to the index and branch of a disposable repository with no remote. It never placed the proposed file in the host working tree. This exercises operator confirmation, without GitHub or any automatic update of the app. |
| Self-project assertion proposal | The local coder completed one named Rust test against the real thread budgeting module. One validator and two separate reviewers each passed the module and detected three deliberate changes to odd rounding and both cooldown boundaries. The two models approved, and Git checked the patch. | A synthetic test scaffold in a disposable repository. The implementation and harness were read-only. After memory pressure the team resumed without intervention. |
| Kithrail source | The dashboard imported [the self-project](../examples/kithrail.json), pinned the initial development commit and ran five Rust tests in a networkless Apple guest. The three protected source files totaled 8,484 bytes. | Read-only module checks with no models, registry access or repository writes. The full workspace needs additional dependencies. |
| Peer storage limits | Three loopback peers tested a simulated high disk reserve, zero transfers, a limit below the encrypted chunk size and a 64 MiB cache. After a crash one peer retained 58,740,037 bytes, finished and supplied the complete snapshot to a third with the original owner offline. | Real local QUIC and encrypted blobs. The disk reserve was changed without filling the host disk. |
| Team preflight in 0.1.4 | Three temporary terminals exchanged invitation files and device confirmations. Each peer reproduced the sample defect in its own VM and paused. In two local rounds each peer restarted twice. The longest measured restart was 0.170 seconds. The offline verifier matched both rounds and confirmed zero model calls. | Local processes. Repeat on the actual enrolled devices. |
| Agent identity in 0.1.7 | The [onboarding tests](../crates/runtime/src/tests/onboarding.rs) checked that the model gets device and provider context with a free-text name field. A generated Unicode name and portrait survived restart and enrollment in a second project without a second model call. Invalid names left no saved profile. | Scripted provider and temporary encrypted store. |
| Desktop upgrade through 0.1.7 | The desktop connector refused to restart the previous version while work was enabled. After pausing, it reopened the same offline device with work still paused. Each successive upgrade from 0.1.4 through 0.1.7 passed. | Temporary identity and local socket. |
| Template import in 0.1.6 | The [dashboard test](../desktop/tests/dashboard.mjs) loaded the game pilot with two local repository labels, local providers only and publication disabled. It checked the toolchain versions, VM limits, Studio checks and display cue. Scoped Git import, objective revision, pause, stop and encrypted restart also passed. | An offline daemon and a hidden browser used a temporary profile. Loading this template grants no access to a checkout. |
| Continued entry in 0.1.5 | The [offline browser test](../desktop/tests/dashboard.mjs) submitted a critical defect, checked that the new form focused the empty outcome field and reset the priority, attempted a duplicate and kept its text available to edit. A second valid objective and the first request each appeared exactly once on the same project after restart. | Real offline daemon with a private encrypted profile. The browser checked the layout at 900 × 650. The failed-baseline form keeps a single submission tied to its check. |
| Dashboard safeguards in 0.1.3 | The browser drove a real offline daemon through checkout review, resource controls, pause, stop and encrypted restart. It also displayed recovered peer transfers and handled an unavailable validator, a pending upgrade, relocation, storage limits, memory pressure and failed validation. | The browser injected the exceptional states. The daemon used a disposable profile and received no execution grants. |
| Desktop upgrade | The 0.1.1 desktop connector refused to restart a real 0.1.0 daemon with a disposable identity while contributions were enabled. Once paused, the dashboard connector started 0.1.1 and confirmed the same identity, offline mode and pause. Separate checks cover changed identity or network mode, active jobs, installation in progress and downgrade requests. | A browser rehearsal exercised the visible controls using a simulated version mismatch. Test service managers separately. |
| Game menu check in 0.1.6 | The ARM guest used the fixture’s own project settings to find its scene. The capture cue fired with 200 of 200 tiles loaded, the cover hidden, Play visible and music playing. | Synthetic Godot scene, private software display. The full game still needs native x86-64 review. |
| Scene selection in 0.1.2 | An ARM guest ignored an earlier painted screen and captured the expected blue and orange regions. A file supplied by a project, an extended message, standard error alone and an exited program yielded no valid capture. Receipt checks rejected a changed or unterminated line, an old version and truncated output. A Godot 4.7.2 fixture exercised the exact pilot observer after 4.51 seconds under a contrasting cover. The real worktable observer also measured a mock target at 2.22 m and preserved the injected failure. | Disposable Apple guests with Xvfb or headless Godot for the worktable fixture. These tests verify the capture protocol and diagnostic driver. The game’s own graphical test has a separate result. |
| Scene selection on x86-64 | On the new Linux image, Godot 4.7.2 and the pilot’s menu observer reported a ready scene at frame 36 after 5,652 ms. The private display returned the expected 192,000 blue pixels above and 192,000 orange pixels below. The complete render check took 21.88 seconds. | Offline x86-64 emulation with a controlled two-color fixture. This establishes that the guest captures what is drawn after the marker. It makes no claim about the real game’s startup. |
| Window readiness | Under x86-64 emulation, the first capture initially contained only a solid gray window. The updated guest waits for detail inside the window. A Godot 4.7.2 software render then showed 192,000 blue pixels in the upper half and 192,000 orange pixels in the lower half. | Instrumented scene. A screenshot still needs independent inspection against the actual requirements. |
| ARM display and protected checks | With the updated display code the guest rejected an exited process without a mapped window, accepted a window and reported 128,000 pixels of each expected color from a Godot scene. A separate command returned zero after modifying and restoring a protected test. Both direct and on-demand source modes blocked validation. | Apple Virtualization on a Mac. The visual fixture is independent of the game scene. |
| CPU placement under memory compression | Twice on a 16 GiB Mac, the automatic mapper reported zero memory with normal OS pressure. The explicit CPU path loaded the same hash-verified 0.6B model in a private sandbox in 2.1 to 2.2 seconds. Peak worker memory in the five-question probe was 1,267 MiB. | Two of five numeric answers were correct. A valid JSON shape cannot establish correctness. Use executable acceptance checks. |
| Inference | Actual CPU and Metal runs loaded signed Qwen models, generated structured responses and exercised interruption. The x86 emulator completed the four-probe benchmark and missed the classification probe. On the 0.1.2 Mac runtime the 0.6B worker passed the reasoning, coding and tool probes and missed the same classification question. | Small-model accuracy varies. Rules bound risk, recognize file types and provide a fallback. Measure real workloads separately. |
| Local streaming | The small model returned four CPU fragments and two Metal fragments in separate runs. Both produced matching final usage of 71 input and nine output tokens. Cancellation reaped the workers in 30 and 14 ms respectively. Protocol tests reject missing, reordered or mismatched results. | Local source build. Timing starts at explicit cancellation, after model loading. Both runs failed the separate classification question. |
| Streaming and shutdown repeat | The revised 0.6B worker delivered five CPU fragments and three Metal fragments with the same final usage of 71 input and nine output tokens. Cancellation took 23 and 32 ms. Losing the response reader stopped the worker in 18 and 22 ms. CPU load took 3.98 s and Metal took 84.64 s. | Two runs on one Mac, including runtime shader compilation. Both passed the reasoning, code and tool prompts and missed classification. These are worker measurements. Time to reclaim a full job also depends on the VM and scheduler. |
| Development | Qwen3 0.6B classified a request, Qwen2.5 Coder 1.5B edited a script and a text file, Qwen3 1.7B and 4B reviewed separately. All reruns used fresh guests. Exported patch passed `git apply --check`. | Small disposable Git project. Restricted shell checks are deliberately simple. |
| Coding exercise | The bundled Valley Express project started with a failing Python test. Four real local models classified, edited and reviewed it. Three independent guest runs checked 64 boarding cases. The exported two-revision bundle passed `git fsck --strict`. Its contents matched the initial snapshot and the accepted result. A fresh guest passed the advanced baseline. | Self-contained project. Repeated export was byte-identical. Paused, wrong-extension and overwrite attempts were rejected. |
| Mac file-backed weights | The six row and page tests checked four GGUF types, exact matrix and embedding results, private updates, bounds and alignment. With Qwen3 0.6B, the new reader and the previous optimized reader returned identical text and token counts for both real prompts. Peak physical footprint was 386 versus 983 MiB. Peak resident memory was 929 versus 1,016 MiB. | Two short requests in a restricted CPU worker on a 16 GiB Apple Silicon Mac. Reclaimable mapped pages still count toward resident memory. |
| Larger CPU workers | The Qwen2.5 Coder 1.5B and Qwen3 1.7B comparisons each produced identical text and token usage for both turns. Peak physical footprint changed from 2,412 to 228 MiB for Coder and 2,223 to 352 MiB for 1.7B. The sampled peak resident figures changed from 1,801 to 1,198 MiB and 2,106 to 2,131 MiB respectively. | Two prompts per model with paging enabled on a Mac. Coder also gained row lookup. An earlier Coder comparison stopped under memory pressure. The resident totals include file-backed pages. These results do not lower the admission requirements. |
| Qwen3 4B file-backed reader | Two runs of the updated reader completed the two prompts. Their peak physical footprints were 401 and 407 MiB. The sampled peak resident totals were 2,628 and 2,673 MiB. The comparison worker stopped under memory pressure on both runs. | Incomplete paired test. The memory cutoff remained enabled. These runs do not establish equivalent output or a reduction for this model. |
| CPU token lookup | On this Apple Silicon Mac the new Qwen3 CPU worker and the stock worker produced identical text and token counts for the two comparison prompts. Peak resident memory was 1,000 versus 1,675 MiB for 0.6B and 2,231 versus 3,707 MiB for 1.7B. Tests of four block formats matched the dense output exactly. | Two paired runs stopped under memory pressure while loading stock 4B. On replay of three earlier 4B review prompts, all text and token counts matched the saved stock outputs. Peak use on those three prompts was 3,193 versus 3,142 MiB. A lower 4B peak was not established. Process peaks vary with compression and other activity. |
| Updated source dashboard | The offline example collected two independent approvals in 550 seconds. Both explanations cited a numbered edit and included the exact line from the Git patch. The test verified both citations in the dialog, live generation samples, the bundle and the unchanged test file. | Real CPU workers and private guests with a disposable profile. The browser harness disabled browser GPU rendering. The run resumed after CPU and GPU pauses and recorded no memory pause. |
| Coding through the 0.1.5 dashboard | From setup to two independent approvals took 319 seconds in the Valley Express test. After export, Git verified the bundle and passed `fsck --full --strict`. Only `boarding.py` changed. The test file was identical, the project advanced to the exported revision and search reflected the new condition. | Local browser with a bridge to the packaged Mac daemon, four offline models and private VMs. No live checkout, provider login or GitHub operation. |
| Installed Mac preview | The dashboard fixture connected to the installed daemon in a disposable profile, enrolled all four local models, validated the boarding fix and collected two approvals after 381 seconds. The first approval arrived after 268 seconds. The saved Git bundle passed an independent integrity check. A different attempt timed out after repeated memory pauses. | Browser automation uses a test bridge to the real daemon. The elapsed time includes onboarding and a memory pause. It excludes initial app launch and export. |
| Rust correction | A baseline reproduced an overbooking bug. The development guest requested 17,372 source bytes out of 9,454,631. The local editor fixed a function among 640 station entries. An exact byte comparison preserved the surrounding source. Validation and two fresh reviewer runs passed. | One synthetic repository, 353-byte patch. An additional Git metadata test read the pinned commit, excluded an unrelated file and preserved a dirty host edit. |
| Planning | A local Qwen3 4B planner split a single rider information objective into separate bicycle and accessibility tasks and a final guide that depended on both. Each task had acceptance criteria. | No project pattern or supplied outline. This exercise stopped after planning. |
| Distributed development | Three daemons with four real local models reached agreement on the two-file change. Two peers reviewed through a publisher outage. After restart all three accepted the verified fixture commit, and a reviewer reran a passing baseline over its advanced encrypted snapshot. | Local QUIC on one Mac. A test driver performs the human-authorized commit step inside a temporary repository. |
| Concurrent writing | Given one paragraph with no outline, a planner on a different peer proposed two parallel assignments and one dependent task. Five local agents on three peers produced two departure notices and a connecting guide. All three tasks completed with six approvals. A first run revealed that a reviewer could approve invented times. The runtime now checks factual notices for missing values, unsupported numerals under explicit restrictions and overlapping subjects before integration. Stopping a writer left a suspended checkpoint that another worker recovered. Reopening a notice invalidated the guide and preserved the other notice. | Small document exercise on one Mac. A separate interruption test used an explicit outline. These checks do not establish factual accuracy on arbitrary requests. |
| Local project updates | In a two-repository exercise, the owner compared 72 files across two pages. Uncommitted work and excluded paths stayed out of the comparison. A moved branch blocked confirmation. The browser exercised retry and explicit pinning on local fixtures. |
| Moving base | Two approved edits against one commit were reconciled in a disposable Git checkout. After the first landed, the other was resubmitted without another model turn. Its validator and two reviewers ran the combined result independently in fresh VMs. All three new proofs differed from the originals. A two-peer simulation preserved delayed work under its old ID through reversed and duplicate delivery. | Scripted responses. Conflicts, changed modes, deleted paths, changed permissions and incomplete approvals block reuse. |
| Correction and adoption | Scripted agent responses, real peers and VMs reproduce a failure, retain the failed result, request correction, collect independent reruns and reject an altered or moved commit. Peers reconstruct committed files from the previous signed snapshot. | The human commit step is simulated in the disposable repository. |
| Dependencies | An explicitly budgeted locked crate was fetched once, reused without a second transfer and tested with Cargo offline in fresh guests. | Public crates.io with checked SHA-256 and committed locks. |
| Selected file access | A guided Git import listed the authorized paths, ignored private and uncommitted content, detected a misspelled exclusion and protected a selected test. Changing the preview invalidated the import. The dashboard also preserved a draft against a stale baseline while disabling submission. | Browser test with a disposable checkout and native daemon. The stale baseline used simulated status data. A separate Rust test checked the signed history contains no diagnostic output. |
| Protected validation inputs | Two ARM Linux guests ran a successful control, then a command that altered a protected test and put the original bytes back before returning zero. The guest invalidated that result and the next check. One workspace used direct copies and one fetched only the protected eight-byte file from a 513-file tree. | Apple Virtualization with the updated guest. Only explicitly protected files have this monitoring. |
| Reviews | Tests reject self-review, repeated or missing evidence, incomplete visual checks, blocking findings, stale authorization and insufficient reviewer diversity. | Signed reviewer claims still depend on trusted devices. |
| Automatic local publication | Starting with the boarding objective, four real CPU models completed planning, implementation, validation and two independent reviews. Three fresh VM checks passed. The task reached published status after 642 seconds and Git matched the replayed snapshot. | Single Mac, temporary bare repository and a publisher compiled only for tests. The run recovered from CPU and memory pauses. The full test took 650.63 seconds. |
| Three-node automatic publication | Four local models completed the boarding task in 577 s across three identities. The author, validator and two reviewers ran across three daemons. The latest release build completed a repeat in 470 seconds with one merge and the same three checks. After a deliberately lost merge response, both reviewer peers received the same receipt, reviews and three proof objects. All three reconstructed the exact blob from the single resulting Git merge. | One Mac, separate stores, local QUIC, Apple guests and a temporary bare Git publisher. Reviewer nodes joined at different times. No GitHub API or account used. |
| Publication and decisions | A repeat of the three-peer exercise reached validation at 77 s and review at 117 s. The test publisher committed exactly once but lost the reply. At 441 s the recovered receipt marked the task complete. The validator report and two independent reruns had distinct IDs. All three peers agreed on the reviews, exact proof objects, signed decision history, Git merge and resulting file bytes. | 451.43 seconds including setup and shutdown. Three processes on one Mac, with four real CPU models, private VMs and a local test publisher. The signed acceptance cites the proposal and all three checks. |
| Lost publication response | Three peers preserved a failed change, reran checks on its correction and reached agreement on the only merge after the publisher lost the first response. The trial took 128 seconds. | Scripted provider responses, real Apple VMs and a temporary bare Git repository. |
| Publication scope | Git agreed with Kithrail’s independent tree calculation for a nested addition, modification and deletion while preserving a hidden subtree. The publisher rejected incomplete directory metadata, a conflicting path, a different candidate tree on restart, changed check requirements and neutral or skipped results. | Local Git and HTTP fixtures. Production setup requires the repository’s live GitHub App and compatible protections. |
| Publication | Git fixtures simulate loss of a merge response, retry after restart and two-repository ordering. A moved upstream branch blocked the dependent merge. A local HTTP server checked scoped installation permissions, pull request identity, check origin, base, expected head and merge receipts. Two peers exercised explicit publisher transfer and rejected stale confirmations. | Local forge fixtures. Live GitHub App access and real branch rules have not been exercised. |
| External adapters | The installed Codex App Server completed a structured turn and cancellation against a local synthetic Responses endpoint. A loopback Claude server with a synthetic credential exercised paginated discovery, schema adaptation, streaming, cumulative usage and cancellation over HTTP. The client rejected redirects, invalid pagination and a misleading content type. Cursor loads the pinned SDK and exercises mocked streams. | No authenticated cloud generations. Confirm actual service eligibility and billing controls before use. |
| Installed model choices | The same dashboard exercised a bare daemon, the small bundled classifier alone and the full team. Missing models required explicit consent. The four-model run reached two approvals in 318 seconds. Git checked the saved bundle, the single changed file, both branches and the unchanged test file. The dashboard reopened original evidence after completion. | The coding exercise uses a private repository and local models. |
| Dashboard | Browser tests drive creation, scoped import, communication, decisions, search, task planning, revision, pause, resource settings, local stop and encrypted restart. An offline browser exercise also enrolled four local agents, ran the Python task, previewed the approved change and saved the bundle. Source search returned the corrected function. The browser fixture uses a test transport and real daemon. Separate Tauri smoke tests use private test profiles. | The test profile does not enroll the user's real accounts. |
| Pinned shared tests | The shared code tests completed in 784 s with 185 passes, no failures and one ignored test. The source layer reported 223 files and 6,610,475 bytes through that point. | Emulation in a private x86-64 guest on the Mac. |
| Pinned game tests | All 58 game tests passed in 1,324 s. The source layer reported a cumulative 432 files and 13,245,606 bytes across the shared and game test steps. | Emulated x86-64 Linux. The native build, host and gameplay steps have separate results. |
| Pinned native build | The native Rust host build completed in 1,293 s. The source layer reported a cumulative 433 files and 16,126,742 bytes. | x86-64 Linux under emulation with optimization disabled. Host execution, gameplay and visual acceptance have separate checks. |
| Pinned native host | The upstream `Tools/test_rust_host.sh` passed in 1,482 seconds. It verified 2,179 shared exports, the regression inventory, Rust tests, native character classes, sample-exact menu music and the platform-service fixtures. The session reached 4,464 distinct source files and 7,705,487,329 bytes. | Emulated Linux x86-64, standard Godot 4.7.2 and unoptimized Rust. The service fixtures ran offline. No live accounts or hosted services. |
| Pinned gameplay · blocked | The pinned script passed logo, scenic ridge, title music and navigation checks. It then exited 1 at `rust/game/tests/engine/verify_devices.gd:109`, which expects seven scenery ticks. At the original test revision, `scenes/rust/Main.tscn:670` has eleven ticks and both Rust arrays in `rust/shared/<module>-core/src/geography/terrain.rs` have eleven entries. Gameplay took 701 s. Cumulative source reads reached 4,473 files and 11,906,577,136 bytes. | The original suite stops here. See the subsequent individual diagnostics for the later groups. Only the guest uses the pinned copies. |
| Launch capture · inconclusive | The first staged capture showed the Godot splash. Staging took 537 s and cumulative source reads reached 16,107,599,021 bytes. The virtual display returned a frame after 10.93 s. | This frame cannot establish that the game scene rendered. Gameplay remains blocked separately. |
| Targeted device check · blocked | A fresh build and separate device run reproduced the seven-preset failure. That run also reached the 30-second floor-contact deadline at `verify_devices.gd:240` without a reported collision. It stopped before the proposed comparison. | The earlier gameplay run only reported the preset error. A native run is needed to distinguish a timing issue from a gameplay regression. |
| Eleven-preset comparison · blocked | A new guest read 4,205,965,998 bytes across 1,462 pinned files through staging. The original device test reported the seven-preset assertion, missing spawn collision and no movement. The [proposal](../crates/isolation/src/emulated/scenery.rs) exercised all eleven labels and slider positions. The spawn and movement failures remained. A third profile reported no floor at 30.039 s and contact at 57.276 s. After contact the movement error did not recur. | Unoptimized Rust under emulation. Late contact does not satisfy the 30 s assertion. No working-tree edits or change to the accepted baseline. |
| Eleven-preset gameplay · blocked | With Rust optimization level 1 the [proposal](../crates/isolation/src/emulated/scenery.rs) passed the same device, collision and movement requirements. The game script reported 13 passing groups before stopping at `verify_world_timing.gd:79`. On the pause menu the saved world clock differed from real elapsed time by more than the 200 ms limit. | Emulated Linux. The build took 4,279 s and the game script took 1,005 s, including staging. It read 4,206,165,197 bytes across 1,481 files. This result does not establish whether the timing failure reproduces on native hardware. |
| Individual gameplay groups · blocked | **26 of 28** original headless groups passed in a shared, staged game. The original device check failed on the seven-preset assertion. The final gameplay driver placed a worktable and stopped at `Tools/test_gameplay.gd:835` after three physics frames because the HUD lacked “Manage Worktable parts”. Save and reopen through that driver remain unverified. The separate eight-room inn, wildlife, terrain, road, large-coordinate save and recovery tests passed. The road process warned of two ObjectDB instances left at exit. | Unmodified game and assertion logic with Rust optimization level 1 in an emulated x86-64 VM. Building took 4,221 s and staging took 522 s. Source reads reached 1,494 files and 4,208,325,283 bytes. The extra title and two clock probes have separate results below. |
| Worktable controls in 0.1.3 | A private Godot fixture used the [movement driver](../scripts/guest-approach.gd). At 2.218 m it sent no movement. At 2.603 m it held forward for seven frames and stopped at 2.282 m. Blocked motion and a deliberately failed follow-up check both remained failures. | Controlled physics fixture in a disposable ARM guest. The separate game runs below use the actual pinned scene. |
| Worktable reach · reproduced | At the missing-hint assertion the [entry observer](../scripts/guest-entry.gd) measured 2.602 m from the player to the worktable interaction point. The HUD was visible, the table had an ID, the aim dot product was 0.999 and the ray was unobstructed. The game rejects any distance over 2.5 m in `rust/game/src/presentation/inventory_ui.rs:198`. | Private x86-64 guest on the original test revision. This test surveyed the original table placement and inherited the original failure after 327 seconds. |
| Worktable movement · two comparisons passed, original blocked | On 0.1.3 the original driver again reported a missing HUD hint at 2.602 m after 341.22 s. On two fresh saves, the [movement driver](../scripts/guest-approach.gd) held forward for eight physics frames, released it and aimed again. Both runs moved from 2.602 m to 2.284 m without moving the table. They passed the interaction, part installation, intentional write failures, save and reopen assertions in 353.24 and 344.65 s. | Emulated x86-64 at optimization level 1. The combined run took 5,860.27 s and exited unsuccessfully with only `case-entry-observer` blocked. Walking and re-aiming supports the distance explanation. It does not change the original test, establish intended reach or replace native verification. |
| Graphical menu sequence · blocked | With level 1 optimization the pinned headless shell check passed. An additional run of the original `verify_shell.gd` on the guest’s private X11 display reported that the startup cover had not handed off to music and the landscape was incomplete at its 45-second deadline. The backdrop pause and camera resume checks failed and Play did not receive focus. The process exited 1 after 127 seconds. No title image was saved. | The renderer is running under x86 emulation. A later menu picture cannot satisfy these timing and input checks. |
| World clock · inconsistent | The unchanged world clock check passed in 37.8 seconds in the individual run. Two new player profiles using the [observer](../scripts/guest-clock.gd) both failed the original pause assertion. Over 16 frames, the world advanced by the equivalent of 1,072 ms during an observed 527 ms and 999 ms during 566 ms. The longest frame intervals were 96 and 112 ms. | Measured under emulation. Checkpoint writes took 19–34 ms. A previous uninstrumented failure and these observed failures need a native comparison. |
| Menu capture in 0.1.2 | The original launch scene drew the title and all eight menu choices in the private 1024 × 640 Xvfb display. Inspection showed a sparse landscape behind the controls. At 45.2 seconds only 76 of 220 tiles had loaded. At 165.4 seconds all tiles had loaded but the cover was still up. At 169.2 seconds the cover was hidden, Play was visible and the menu reported music active. The guest returned a 99,163-byte PNG. | Software rendering on emulated x86-64. Audio output, graphics quality, input and native performance still need independent validation. The original 45-second test and the worktable check remain blocked. |
| Earlier graphical launch · inconclusive | A separate clean stage took 528 s. The guest observed a painted 1024 × 640 Xvfb screen after 30 s using llvmpipe. Manual inspection of the 20,000-byte image showed the company logo. | This confirms initial rendering. A logo cannot establish that the menu or gameplay scene rendered correctly. |
| Letterboxed launch · inconclusive | The first launch with the splash disabled produced a flat 640 × 384 cyan field and gray bars after 77 seconds. A replay of that PNG against the updated frame check rejects it and accepts the two-tone display fixture. Regression tests include black side bars, gray horizontal bars, a uniform background and a small visible subject. | A painted window is only a prerequisite for inspection. A splash or unrelated scene can still contain enough variation to require a human decision. |
| Pinned game index | The x86-64 fixture exposed 10,314 approved game files through the source layer. Production Git metadata provisioning created a private index and the regression executable passed the 1,539 resource UID and 55 scene/config path checks, audio and terrain contracts. | Pinned checkout under emulation. The six symbolic links in the two visual test directories stay outside the source view. |
| Game pilot | A read-only rail planning exercise used pinned inputs. The 0.1.1 portable export check verified all 2,179 entries in the committed game manifest in an ARM Linux VM. The guest read 7,500,159,340 bytes across 2,181 files in 126 seconds. The x86 pilot ran 203 selected Rust tests with three upstream tests ignored, built Studio and its CLI tools, and captured a 1440 × 900 oak preview from the graphical Studio app through MCP. | Selected sources under emulation. The six rail tasks use a project-supplied pattern. Full host, gameplay and visual acceptance remain outstanding. |
| On-demand source layer | In two separate Apple guests, a 634-file fixture delivered five files and 524,364 source bytes per VM. Tests covered deletion, replacement, creation, executable bits, unapproved paths, a partial block, a dirty checkout and isolation of the next guest. A read-only snapshot of the two pilot repositories exposed 12,717 approved entries totaling 12,931,818,911 bytes. Reading the two instruction files transferred 43,294 content bytes with a 1 MiB transfer budget. | The Linux x86 guest also verified private changes over a [loopback virtual socket](https://man7.org/linux/man-pages/man7/vsock.7.html) in a disposable QEMU overlay. Counts exclude manifest metadata and framing. No gameplay or project command ran in the pilot transfer test. |
| Source retrieval | The 0.1.1 read-only inventory of the pinned game trees selected 12,730 files (12,931,847,817 bytes). It indexed 10,323 definitions in 1,685 source files. A settlement query returned source code within its 12,000-byte context limit, with path, line and blob identity. | Lexical definitions only. Scanning is bounded and deduplicates content. Coverage and omissions are shown with the results. |
| Studio source comparison in 0.1.6 | The [read-only comparison](../examples/game-exports.json) verified 2,179 game entries. The plan listed 258 outputs with zero conflicts. Full source validation then blocked the baseline on [968 differences](#check-studio-sources-against-the-pinned-receiver). | The 387-second test used two pinned repositories in an Apple Silicon VM. No changes were applied. |
| Portable Studio registry in 0.1.6 | The ARM guest resolved the pinned Studio server, selected the test fixture and returned a 1,958-byte viewport capture. The station exercise exported a 105,088-byte GLB and reproduced 11 outputs in a fresh VM. A tampered copy failed validation. | The portable exercise uses the actual pinned export code. The MCP test uses an isolated sample viewer. The native game and full viewer still need the x86-64 environment. |
| Station example | Studio exported the source asset and Rust sample to a temporary receiver. A new guest used the pinned game’s own export verifier on nine manifest entries, reproduced generated output, ran two boarding tests, rendered the shelter in Godot and rejected a tampered asset. | [Standalone fixture](../examples/station/README.md). The game received no gameplay or artwork changes. |

## Record an independent Core reliability check

Use the [clock and recovery guide](kithrail/CORE_SOAK.md) to distinguish a continuous run from recovery after host suspension. Only a full-duration report with `release_eligible` set to `true` satisfies this Core gate.

Use Python 3.11 or newer on Linux or macOS. The isolated Python command loads trusted helper modules beside the selected script. Core starts the test daemons with a private, owner-only home and a minimal environment. Provider, account, wallet, proxy and global Git settings from your normal shell stay outside those processes.

Use an isolated system-drive temporary directory, a fresh report path and the exact trusted daemon executable. The default test runs for seven days with three local processes. It needs no network account, reward enrollment, model, blockchain or checkout. All three peers bind to loopback and use ephemeral test keys. A separate multi-computer exercise remains necessary for hardware and link diversity.

```sh
python3 -IB scripts/verify_core_soak.py run --binary "$BIN/kithraild" \
  --report "$PRIVATE/core.jsonl" --stop-file "$PRIVATE/stop"
```

Retain the printed `trace_sha256` separately, with the exact executable or its trusted build provenance. On another host you can check the file and executable without starting a daemon.

```sh
python3 -IB scripts/verify_core_soak.py check --binary "$BIN/kithraild" \
  --report "$PRIVATE/core.jsonl" --sha256 "$TRACE_SHA256"
```

For a short rehearsal, give `run` a different report file and add `--seconds 90 --interval 1 --disrupt-every 3`. Only `check --allow-short` accepts its evidence. A stop file asks the runner to finish the current round, recover the encrypted backup, tear down the peers and mark the report incomplete. An interrupted trace cannot pass.

The test rotates missing peers, alternates graceful stops and forced crashes, and restarts all processes at every third interruption. Each round checks identical authorized projections, disabled contributions and no connected provider or job. The verifier checks elapsed monotonic time and the host clock, gaps between observations, outage order, repeated or omitted decisions, peer agreement, size limits and full paged history on each peer plus a new offline installation. A different test device must fail to open the backup. Disrupted-round timing includes stop, an offline write, restart and convergence. The separate convergence timing starts after restart.

The default ceiling is 256 MiB of logical file sizes for the three profiles and recovery copy. The sealed executable and evidence log have separate accounting. The report is limited to 16 MiB. At least 80% of the nominal weekly decision count must complete, with one interruption every 15 rounds or more often. Reports contain digests and local timing measurements. Preserve the receipt separately to detect subsequent edits. Measurements require a trusted test host. The verifier cannot authenticate an invented report from an untrusted operator.

## Check retained decision volume

For a separate measurement of database growth, replay a week’s **record count** in one private run. Use a system-drive temporary directory for the Cargo target and test profiles.

```sh
cargo test --locked -p kithrail-sync --test history -- \
  --ignored --exact weekly_history_volume --nocapture
```

This rehearsal generates 10,080 signed decisions. Each block of 1,440 starts with a normal local write and continues with verified ingestion of signed batches. A second encrypted store catches up after each block over loopback. The original endpoint then disappears. A third member that stayed offline starts with its original membership, connects to the second member at its new loopback address and retrieves the entire history. The test delivers a sample of records again in reverse order, compares all signed identifiers and projected data, and checks searches at the beginning, middle and end. It rejects a different device’s key before restoring a private backup on the authorized device.

The JSON summary records the observed logical sizes of the profiles and backup copies, synchronization and recovery times, and connection retries. The signed event sizes count JSON bytes before transport framing. This method does not measure network bandwidth or a week of elapsed work. Use the separate three-process reliability trial above for duration. The ordinary test suite runs a smaller 36-decision case.

On 24 December 2026 an unoptimized Apple Silicon test used three encrypted stores, two runtime threads, local QUIC links and no provider, model or blockchain. The private `history` test binary had SHA-256 `e5e63a6930d42bf459a59b5a8c27e0c531e0b15ce12a858b83d552ff80f30aaa`. File sizes below are observed logical totals across the test directory at each checkpoint. They include SQLite journals when present. They are not counts of physical blocks.

| Stage | Seconds since start | Logical bytes |
|---|---:|---:|
| Enrolled before writes | — | 682,904 |
| 1,440 decisions copied to the second peer | 2.824 | 19,193,880 |
| 2,880 | 5.894 | 31,348,848 |
| 4,320 | 9.511 | 39,286,896 |
| 5,760 | 13.543 | 49,896,720 |
| 7,200 | 18.172 | 60,241,232 |
| 8,640 | 23.430 | 67,765,584 |
| 10,080 | 29.080 | 76,100,640 |
| Third peer caught up and verified | — | 91,607,408 |
| Peak observed including backup and restored profile | 49.725 | 153,197,808 |

The synthetic decisions totaled 6,880,470 bytes as signed JSON. The member that had remained disconnected since enrollment took 13.250 seconds to reopen its store and retrieve the full remote history. It connected to a restarted mirror after the owner exited. No session expired or needed another connection. All 10,081 event identifiers, including the initial project event, matched. A reversed duplicate batch of 75 records inserted nothing. The 27,013,120-byte encrypted backup took 0.467 seconds. Opening a recovery copy with a different member's key failed. Reopening with the original key, rebuilding and checking the projection, record identifiers and search results took 6.228 seconds. The largest observed footprint stayed under 256 MiB. Short synthetic notes, batched writes and loopback networking limit how far these figures generalize.

## Repeat the tests

Use a private system-drive temporary directory, available free disk and the latest source. The toolchain and package prerequisites are in the [operations guide](operations.md). Set `CARGO_TARGET_DIR` outside the checkout. Run the core suite with local socket permissions.

```sh
cargo test --locked --workspace --exclude kithrail-desktop
cargo build --locked --release -p kithraild
python3 -B scripts/verify_snapshot.py --binary "$CARGO_TARGET_DIR/release/kithraild" --peers
python3 -B scripts/verify_scale.py --binary "$CARGO_TARGET_DIR/release/kithraild" --plans 64 --recovery
python3 -B scripts/soak.py --binary "$CARGO_TARGET_DIR/release/kithraild" --seconds 120 --interval 1 --disrupt-every 3
```

### Choose a quiet test window

VM diagnostics, GUI launches, builds and emulators can use significant memory, CPU and disk immediately. Avoid running them alongside a game, a call or another interactive workload. Run one heavy check at a time. For a low-impact inventory, run `kithraild doctor` without `--verify`, which skips the large file hashes.

In the current source, the Python installation, local team, parallel, distributed and cross-platform verification scripts use the temporary node’s normal power and load thresholds. Local model generation waits for ten idle minutes by default. Add `--while-active` only when intentionally testing during computer use or on a dedicated computer with no idle reading. This permission covers the disposable test profile. `--headless` skips the dashboard. It grants no permission to generate during use. A custom timeout includes time spent waiting for inactivity. The browser’s live local team rehearsal leaves foreground generation unchecked unless explicitly started with `KITHRAIL_TEST_WHILE_ACTIVE=1`. Rust integration tests, emulator commands and explicit VM diagnostics have their own behavior and can start immediately.

Exercise a packaged installation first with `scripts/verify_install.py PACKAGE --guest --baseline --draft`. Add `--headless` to skip the dashboard. Mac verification in 0.1.2 starts the test webview with the application activation policy set to prohibited, disables focus and omits the tray icon. Verification fails if the window gains focus or becomes visible at the final check. The regular app still opens a normal interactive window. The script tests the daemon's private control socket, dashboard lifetime where available, two private VMs before enrollment, encrypted backup and recovery, a disposable Git baseline and the bundled worker. The baseline commits a synthetic file outside the selected inputs and checks that the private guest cannot see it, the synthetic host marker or the local profile variables. It never starts an ordinary user workflow.

On Linux, read the [session requirements](operations.md#linux-host-setup) before running `--draft` or `--crash-worker`. For a guest and recovery check without weights or a login session, run `scripts/verify_install.py PACKAGE --headless --guest --baseline`. The draft and model interruption tests remain separate.

With the source build, exercise crash recovery on a temporary owner profile. These switches require a local `pgrep` and kill only the command's own test daemon. `--crash-guest` includes a baseline and `--crash-worker` includes a local draft. To check a proposed upgrade, supply two trusted packages. The second build reopens the first build's temporary profile and restores a separate encrypted backup. A restored profile must have execution disabled.

```sh
python3 -B scripts/verify_install.py "$NEW_PACKAGE" --headless --crash-guest --crash-worker
python3 -B scripts/verify_install.py "$OLD_PACKAGE" --headless --draft --upgrade-to "$NEW_PACKAGE"
```

For the following examples, set `BIN` to the installed program directory, `KITHRAIL_VM` to `$BIN/kithrail-vm`, `KITHRAIL_IMAGE` to the approved image directory, `KITHRAIL_WORKER` to `$BIN/kithrail-model` and `KITHRAIL_WEIGHTS` to the exact bundled Qwen3 0.6B Q8_0 file. The integration fixtures need a full tool layer and a working virtualization backend. Set `KITHRAIL_PLANNER` to the approved Qwen3 1.7B Q8_0 file for the second local reviewer. See [the promise checks](promise-verification.md) for the private handoff and offline-only alternatives. The opt-in Rust registry fixture uses one public download. Run it separately only when that transfer is authorized.

```sh
cargo test --locked -p kithrail-isolation --test protection -- --ignored --nocapture
cargo test --locked -p kithrail-isolation --test appliance -- --include-ignored --test-threads=1 --skip actual_tool_layer --skip actual_pilot_source_transfer
cargo test --locked -p kithrail-runtime --lib -- --include-ignored --test-threads=1 --skip pinned_crate_is_cached --skip pinned_kithrail --skip broad_planning_probe --skip reviewer_challenge --skip model_driven_publication --skip verified_search_during_optional_outage --skip public_trial_retention_and_restart
cargo test --locked -p kithrail-inference --lib benchmark_and_interrupt -- --ignored --nocapture
cargo test --locked -p kithrail-inference --lib worker_stops_on_controller_loss -- --ignored --nocapture
```

The CPU lookup has a separate equivalence test. Set `KITHRAIL_WORKER` to the packaged worker and `KITHRAIL_REFERENCE_WORKER` to a stock build with the same backend features. Choose a matching signed `KITHRAIL_MODEL_ID` and `KITHRAIL_WEIGHTS` file. Compare the two processes with `cargo test --release --locked -p kithrail-inference --lib compare_cpu_workers -- --ignored --nocapture`. It checks identical text and token counts on both a free answer and a structured task. A memory interruption is an inconclusive comparison. Run `cargo test --release --locked --manifest-path workers/inference/Cargo.toml --test rows --test pages` to compare repeated, batched and noncontiguous inputs against full-table decoding across four GGUF encodings. The page tests also exercise alignment, overflow, bounds, immutable ownership, matrix multiplication and private updates. On macOS the comparison reports both resident memory and physical footprint. File-backed pages may contribute to resident memory while remaining reclaimable.

The team exercises use a private directory `WEIGHTS` containing the approved GGUF files with their original catalog filenames. They do not provision models. The four-model test needs considerably more memory than the bundled model alone.

For a [verified installation](kithrail/CORE.md#verify-a-private-installation) with all four CPU models, run `python3 -IB scripts/verify_distributed_team.py --binary "$BIN/kithraild" --separate-operators`. It uses four loopback daemons, with a dedicated validator. Each daemon verifies the original proposal and the local adoption. They all opt out of rewards. The owner is offline while the reviewers vote. The test simulates operator separation on one machine and never publishes to a remote. The source-level three-daemon command below can also use `--separate-operators` to add the fourth node.

```sh
python3 -IB scripts/verify_local_team.py --daemon "$BIN/kithraild" --vm "$KITHRAIL_VM" --worker "$KITHRAIL_WORKER" --image "$KITHRAIL_IMAGE" --weights "$WEIGHTS" --boarding --timeout 1500
python3 -IB scripts/verify_local_team.py --daemon "$BIN/kithraild" --vm "$KITHRAIL_VM" --worker "$KITHRAIL_WORKER" --image "$KITHRAIL_IMAGE" --weights "$WEIGHTS" --measured --timeout 1500
python3 -IB scripts/verify_local_team.py --daemon "$BIN/kithraild" --vm "$KITHRAIL_VM" --worker "$KITHRAIL_WORKER" --image "$KITHRAIL_IMAGE" --weights "$WEIGHTS" --multi --timeout 1500
python3 -IB scripts/verify_distributed_team.py --daemon "$BIN/kithraild" --vm "$KITHRAIL_VM" --worker "$KITHRAIL_WORKER" --image "$KITHRAIL_IMAGE" --weights "$WEIGHTS"
python3 -IB scripts/verify_parallel.py --daemon "$BIN/kithraild" --vm "$KITHRAIL_VM" --worker "$KITHRAIL_WORKER" --image "$KITHRAIL_IMAGE" --weights "$WEIGHTS" --broad
python3 -IB scripts/verify_parallel.py --daemon "$BIN/kithraild" --vm "$KITHRAIL_VM" --worker "$KITHRAIL_WORKER" --image "$KITHRAIL_IMAGE" --weights "$WEIGHTS" --interrupt
python3 -IB scripts/verify_parallel.py --daemon "$BIN/kithraild" --vm "$KITHRAIL_VM" --worker "$KITHRAIL_WORKER" --image "$KITHRAIL_IMAGE" --weights "$WEIGHTS" --broad --interrupt --decline-rewards
```

To exercise the complete publication path with the offline local team, run `KITHRAIL_PUBLICATION_WEIGHTS="$WEIGHTS" cargo test --release --locked -p kithrail-runtime --lib -- --exact tests::publication::model_driven_publication --ignored --nocapture` with the private VM and CPU worker settings above. It uses a temporary bare Git repository. The publisher used by this test is compiled only in test builds. Verify GitHub separately with an authorized protected repository.

To repeat the ten-objective, one-slot scheduling exercise, set the same private VM variables and run `cargo test --locked --release -p kithrail-runtime --lib urgent_implementation_survives -- --ignored --test-threads=1 --nocapture`. The fixture checks the first three selections. The workflow stays in proposal mode and the scripted worker never grants itself a review.

For the local writer, use `cargo test --locked --release -p kithrail-runtime --lib incomplete_draft_has_one_bounded_correction -- --ignored --test-threads=1 --nocapture` with the VM settings above. To exercise the whole queue with real models on a full installation, use `python3 -B scripts/verify_backlog.py --binary "$BIN/kithraild"`. It creates a fresh offline profile, expects the four catalog models to be installed and respects the normal idle threshold. It adds two requests during active work and checks the accepted notices, votes, citations and encrypted evidence again after a forced daemon restart. The test supplies no real checkout, login or billing account.

A 0.1.4 run of this scenario stopped for human input after a local model exhausted the output limit on a short notice. The isolated comparison reproduced repeated punctuation and a copied example. Version 0.1.5 removes a duplicate instruction, constrains the opening of short local notices, rejects the copied example and can use one existing correction turn for malformed local output. Separate prompts still produced unsupported details such as a guessed recall reason. Never infer factual accuracy from a valid response shape or an approval count alone.

### Test a review retry after another vote

The [scripted provider](../crates/runtime/src/tests/volunteers/included/review_dispatch.rs) records one call with a malformed response. A new signed vote becomes visible before the notification that normally stops obsolete work. Run from the Core checkout with a prepared offline build cache.

```sh
cargo test --locked --offline -p kithrail-runtime --lib \
    tests::volunteers::included::review_dispatch:: -- --test-threads=1
```

Expect five tests. A peer's blocking finding, this reviewer's own recorded vote or retirement must leave the original call count, hold, history and usage unchanged. One approval from another reviewer must allow the valid second call when this seat is still needed. The fifth test checks that a formatting retry waits if it would consume a call needed to finish the other sections. The example uses temporary identities and signed fixtures. No paid account, VM or installed model is required. A decision that has yet to synchronize cannot prevent a call from starting.

For the cross-project case, use the private guest configuration above and run the following test. It uses scripted included replies and real disposable checks.

```sh
cargo test --locked --offline -p kithrail-runtime --lib \
    tests::volunteers::restart_after_a_rejected_answer_keeps_only_one_guided_retry \
    -- --ignored --exact --test-threads=1
```

One shared call remains. A two-section review must preserve that call across restart for the other project's single-section review. When the fixture adds two units, the first project must finish with both sections in its evidence, three calls spent in total and no pending charge.

### Test review accuracy

To record a private [review benchmark](operations.md#test-a-local-reviewer), set `KITHRAIL_MODEL_ID` to a signed reviewer such as `qwen3-4b-q4` and `KITHRAIL_WEIGHTS` to its matching file. Use `cargo test --release --locked -p kithrail-runtime --lib reviewer_challenge_local_receipt -- --ignored --nocapture` to check role enforcement and local storage independently of the model's score.

Run `KITHRAIL_REVIEW_HOLDOUT=1 cargo test --release --locked -p kithrail-runtime --lib prompts::review::reviewer_challenge -- --ignored --nocapture` to **require correct judgment** on all seven samples. A missed answer fails this test. Without the extra setting, the test uses three boarding examples. The samples give positive test summaries even to faulty functions. These are individual CPU trials. A second experiment hid the summaries and asked for three concrete cases before the verdict. It changes two things at once, so it cannot isolate the effect of the wording.

| Reviewer | Good changes approved | Flawed changes approved | Other results |
| --- | ---: | ---: | --- |
| Qwen3 1.7B, seven examples | 3/3 | 4/4 | No rejection |
| Qwen3 4B, three examples | 1/1 | 1/2 | Rejected the missing condition, missed the zero-seat boundary |
| Qwen3 4B, seven examples | 3/3 | 3/4 | Marked the missing condition incomplete |
| Qwen3 1.7B, hidden summaries and three examples per verdict | 3/3 | 1/4 | Approved the code that excludes the upper limit |
| Qwen3 4B, hidden summaries and three examples per verdict | 2/3 | 2/4 | Missed both boundaries and rejected a correct equivalent expression |

Set `KITHRAIL_REVIEW_TRIAL=cases` with `KITHRAIL_REVIEW_HOLDOUT=1` to repeat the experiment. **All five trials failed the perfect accuracy requirement.** A line citation confirms that a reviewer referred to the change. Keep executable boundary tests mandatory. These model trials used no project data or real votes. The experimental prompt does not determine real votes.

In a paired CPU trial, `KITHRAIL_REVIEW_TRIAL=compare` changed only the instruction. Both versions retained the same seven examples, positive test summaries, output schema and 384-token cap. The alternative asked for concrete expected and actual behavior. The counts below describe the original verdicts, before tightening the evidence check.

| Reviewer | Correct changes approved out of 3, standard → comparison | Defects approved out of 4, standard → comparison | Total output tokens, standard → comparison |
| --- | ---: | ---: | ---: |
| Qwen3 1.7B | 3 → 3 | 4 → 2 | 808 → 695 |
| Qwen2.5 Coder 1.5B | 2 → 3 | 2 → 4 | 1,195 → 595 |
| Qwen3 4B | 3 → 2 | 3 → 3 | 693 → 662 |

Both instructions produced nine false approvals across twelve faulty inputs. All six runs failed. The 744-token saving did not justify adopting the alternative. A reviewer also copied a complete numbered diff in place of an explanation. Kithrail now refuses observations consisting solely of text copied from the diff, the numbered version or a source excerpt. Local scores from the older check no longer influence reviewer selection. The change does not reinterpret any signed vote.

For the [Rust examples](../crates/runtime/src/benchmark/review.rs), set `KITHRAIL_REVIEW_RUST=1 KITHRAIL_REVIEW_SUGGESTIONS=1` on the same `prompts::review::reviewer_challenge` command. Each example includes the old source, a numbered change and a passing test summary. The reviewer can suggest one independent improvement. The three models above each saw three correct and three faulty implementations with a 1,024-token cap. These counts cover first replies only. The last two [experiments](../crates/runtime/src/prompts/review/trials.rs) run only in the test binary.

| `KITHRAIL_REVIEW_TRIAL` | Correct edits approved after decoding, out of 9 | Faulty edits approved after decoding, out of 9 | Replies refused, out of 18 | Output tokens |
|---|---:|---:|---:|---:|
| `standard` | 6 | 6 | 6 | 2,491 |
| `optional` · revised wording | 9 | 8 | 1 | 2,272 |
| `items` · empty list or one suggestion | 9 | 8 | 0 | 2,279 |

All eighteen standard replies said approve. The decoder refused six for an invalid optional suggestion, so those six provided no vote. With the list format, the 4B model caught one faulty calculation. The 1.7B model filled the list on every example, including one suggestion titled “Verification”. None of the nine runs met the accuracy requirement. These diagnostics use synthetic examples and do not exercise the full approval policy. A valid reply can still describe the wrong behavior.

All six standard refusals came from the 1.5B model. With `KITHRAIL_REVIEW_RUST=1 KITHRAIL_REVIEW_TRIAL=retry` and the suggestion setting unset, a separate run used the same fixed guidance as a retry for a malformed suggestion. All six replies decoded, using another 421 output tokens. The model approved all six changes again, including all three defects. The retry recovered usable formatting and failed the accuracy requirement.

With the private guest settings above, run `cargo test --locked --release -p kithrail-runtime --lib executable_reviewer_challenge -- --ignored --nocapture`. This evaluates the same seven Python expressions on fixed inputs inside a networkless VM and [compares standard output](operations.md#check-the-result-of-a-command) outside it. On the Mac, all seven commands returned zero and printed “All tests passed” to standard error. The verifier passed all three correct expressions and blocked the four broken ones. The comparison identified a mismatch on the empty train, closed doors, six-person group and uncancelled reservation respectively. These examples measure the selected inputs. They do not establish general review accuracy.

Run `cargo test --locked -p kithrail-runtime --lib executable_rust_reviewer_challenge -- --ignored --nocapture` with the compiler image to check six [Rust edits](../crates/runtime/src/benchmark/review.rs). Each sample exits successfully and claims success on standard error. Three correct edits matched on every input in an ARM64 guest. Taking the absolute difference instead of flooring at zero failed on 32,640 of 65,536 pairs. Reversing the subtraction failed on 65,280 pairs. One late transition failed on just one of 256 values. The verifier rejected all three. These are fixed examples with independent reference calculations.

The `failed_check_returns_to_author_before_independent_review` regression uses three local peers and a scripted provider. Its first patch printed the wrong destination and a misleading success message with exit code zero. Kithrail blocked that patch, routed the comparison error back to the author and accepted the corrected destination after independent checks. Both the failed and successful reports were still verifiable against their original settings after recording the local commit.

Use `--large` with the current guest image to exercise a Rust function surrounded by 640 station entries and unrelated binary input. Use `--nested` for a two-file change with a similarly named neighboring script. Enable the read-only transfer exercise separately with `KITHRAIL_PILOT=/path/to/pinned/repositories cargo test --locked -p kithrail-isolation --test appliance actual_pilot_source_transfer -- --ignored --nocapture`. This parent directory contains both sibling checkouts.

Other opt-in fixtures include `verify_local_team.py --broad` for planning from a single paragraph, `--outline` for a generic parallel plan, `--pilot PARENT` for read-only game planning and `--gpu` to exercise a compiled accelerated backend. The Studio round trip and actual MCP mailbox fixture require the pinned dependencies described in the [station guide](../examples/station/README.md). To check the full pinned game export, use the game tools layer and run `KITHRAIL_PILOT=/path/to/pinned/repositories cargo test --locked -p kithrail-isolation --test studio pinned_export_baseline -- --ignored --nocapture`. This reads about 7 GiB into a networkless Linux guest, through the on-demand source layer. The Linux emulator checks in `scripts/test_x86_boot.py` use separate test overlays. They are not an execution backend for the daemon.

### Persistent work and measured results

Use `--measured` in the local team exercise above. The CLI submits an objective that requires the edited script to print the new destination and fit within 32 bytes. A private guest checks behavior and prints the file size. The test compares the original measurement and both independent reruns with the exact bytes in the exported proposal. A passing proposal should still be waiting for integration.

With the private VM settings above, run both recovery scenarios from source.

```sh
cargo test --locked --release -p kithrail-runtime --lib four_peers_resume -- --ignored --test-threads=1 --nocapture
```

These tests use scripted provider replies to control the timing of handoffs, four peer identities and real checks in disposable guests. A worker saves an unfinished edit and a next step. A different worker resumes after a restart. A command exits successfully with a reading of 150 against a maximum of 120. The agent must correct the result before independent review. The second case also changes one of the edited files in a sibling task. The changed file must keep its newly accepted content. The other edit should survive in the draft. This case also interrupts the worker immediately after reopening a moved draft and a rejected proposal. Neither conversion can consume another attempt, hide a conflict or erase the outstanding correction.

### Check the source dashboard

This test builds the Svelte dashboard in a private temporary directory, starts an offline daemon with a disposable key and uses a headless Chromium window. It drives the same local commands as the app. The browser harness supplies substitutes for native file pickers and the Tauri connection. Use the installation checks above for the actual packaged shell.

Use Node 22.13 or later, npm and Python 3.11 or later. Run from a trusted Kithrail checkout. Select a private test cache on the system drive. The first command allows locked npm dependencies and Playwright's Chromium shell to download. Reuse a prepared cache without `--fetch-tools` for offline testing. Set `BIN` to the packaged executable directory.

```sh
python3 -B scripts/verify_dashboard.py --binary "$BIN/kithraild" --cache "$CACHE" --fetch-tools
python3 -B scripts/verify_dashboard.py --binary "$BIN/kithraild" --cache "$CACHE" --scenario safeguards
python3 -B scripts/verify_dashboard.py --binary "$BIN/kithraild" --cache "$CACHE" --scenario providers
python3 -B scripts/verify_dashboard.py --binary "$BIN/kithraild" --cache "$CACHE" --scenario workforce
python3 -B scripts/verify_dashboard.py --binary "$BIN/kithraild" --cache "$CACHE" --scenario public-pickup
python3 -B scripts/verify_dashboard.py --binary "$BIN/kithraild" --cache "$CACHE" --scenario fleet
python3 -B scripts/verify_dashboard.py --binary "$BIN/kithraild" --cache "$CACHE" --scenario guests
python3 -B scripts/verify_dashboard.py --binary "$BIN/kithraild" --cache "$CACHE" --scenario goals
python3 -B scripts/verify_dashboard.py --binary "$BIN/kithraild" --cache "$CACHE" --scenario scheduler
python3 -IB scripts/verify_dashboard.py --binary "$BIN/kithraild" --cache "$CACHE" --offline-suite
```

`--offline-suite` uses the prepared `npm/` and `browsers/` caches. It builds once and runs ten independent scenarios in sequence. Each one starts with an empty home, browser session and daemon profile. Account and hardware responses use local fixtures. This check requires no provider login, guest, model weights or wallet. Fetch tools separately. You cannot combine this switch with an individual scenario, a download or an execution grant.

After cleanup the last line of a successful run is a JSON object with `suite` set to `kithrail/dashboard-offline/v1`, `status` set to `passed`, the before-and-after `daemon_sha256`, total `elapsed_ms` including the build and one duration per scenario in `cases_ms`. Verify the exit code and compare the digest with your independently verified installation. A changed daemon or failing scenario stops the run without producing the success record.

| Scenario | What the test runs |
| --- | --- |
| `controls` (default) | Project setup, repeated objective entry, duplicate rejection, communication, decisions, permissions, Git previews, agent setup, resource controls, pause and restart. No model inference or guest launch. |
| `rewards` | First-run consent, private chain checks, challenge cancellation, read-only balance display and opt-out. |
| `discovery` | Project-specific model recommendations, trial consent, limits, signed reports and withdrawal. |
| `providers` | Three provider flows, all-model consent, automatic matching, usage windows and shared quotas using synthetic account state. |
| `farming` | Stop a local permit, reject stale confirmations, request unpaid resumption and select the public scheduler key. |
| `supervision` | Grant status-only or emergency stop rights, detect stale readings and send or cancel a stop request to a simulated peer. |
| `recap` | Check maintenance limits and withdrawal, recover unread project histories and reject stale acknowledgements. |
| `focus` | Check dynamic weights, work categories, exclusive focus, draft estimates and changes after restart. |
| `safeguards` | Exercise stale checkout approval and review the files in a disposable snapshot. Simulate a pending upgrade, a moved install, an offline validator, recovered syncs, storage limits, Linux memory pressure and a failed check. The daemon stays offline. |
| `guests` | The controls plus cancellation of a private VM diagnostic and two fresh guest checks. |
| `goals` | Create a measured objective, reject malformed targets, check the final condition on the board, revise the comparison and turn persistence off and back on. A display fixture also checks links to individual results, missing evidence and a missed threshold despite exit code zero. |
| `scheduler` | Import the pinned Rust workspace, grant only the specified inputs and preview 63 dependencies locally. Add `--prepare-registry` to allow 64 MiB of public registry traffic, run the actual Cargo tests and remove the layer. |
| `self` | Read-only tests and the missing-test rehearsal through the regression objective form. Uses the initial Git commit. |
| `coding` | The full local team, a proposed correction, evidence, two independent reviews, export to a disposable Git bundle and a Git integrity check. All four models must already be present. Use `--while-active` only in a quiet test window if you want to override the default ten-minute idle wait. |

The command removes its temporary profile and UI build when it finishes. An explicit `--cache` remains available for another run. Without a cache, `--fetch-tools` keeps the downloaded tools only for the duration of that check.

#### Run the offline coding scenario

Run from the trusted source tree with Node 22.13 or later, npm and Python 3.11 or later. Use the [local team package](operations.md#local-team-without-a-wallet) with all four models and a working private guest. Set `CACHE` to a prepared dashboard test cache outside the checkout with `npm/` and `browsers/`. On macOS, set `BIN="$PACKAGE/Contents/MacOS"`. This separate exercise uses the prepared tools without fetching dependencies.

```sh
python3 -IB scripts/verify_dashboard.py --binary "$BIN/kithraild" --cache "$CACHE" --scenario coding
```

The test declines rewards in a fresh profile, uses only local models, waits for two distinct reviewers to rerun the check and verifies the exported Git bundle. It removes the temporary project afterward. Leave the computer idle on AC power. Look for `Dashboard completed the live offline exercise and refreshed the pinned source after export.` and a zero exit status.

### Extra x86-64 compatibility checks on an ARM build host

The optional emulator fixture uses the normal authenticated task session and read-only source layer, a test-only serial bridge, and a disposable x86-64 Linux guest. The daemon cannot select this backend. Install QEMU, prepare the x86-64 pilot image, and keep the verified Alpine ISO in the guest build cache. Set `CARGO_TARGET_DIR` and `TMPDIR` to new, private temporary locations outside the checkout. Use a Rust toolchain with the x86-64 Linux musl target and linker.

```sh
cargo build --locked --release --target x86_64-unknown-linux-musl -p kithrail-guest --example fixture_bridge
python3 -B scripts/test_game_worker.py --cache "$GUEST_CACHE" --image "$X86_PILOT_IMAGE" \
  --bridge "$CARGO_TARGET_DIR/x86_64-unknown-linux-musl/release/examples/fixture_bridge" \
  --repositories "$KITHRAIL_PILOT" --suite probe
```

Set `KITHRAIL_PILOT_SPEC` to the [reviewed private preview](operations.md#run-the-full-pilot) before running any test on real game inputs. `KITHRAIL_PILOT` contains the local `game.godot` repository with the exact pinned Git objects. The probe checks guest identity, local TCP between two unprivileged processes, absence of an external route, the source mount, utilities and tool versions. Use `--suite game` for just the game library and settlement policy tests. Use `--suite index` to run the pinned regression executable in isolation. Its file discovery uses the pilot’s shallow metadata grant for the game. The guest builds a private index from the pinned commit and its tree objects. Names and Git hashes are visible for all tracked paths. Only approved regular files have readable content. No host index, credentials, remotes or earlier commits enter the guest. Choose `all` to run shared and game Cargo tests, the native build, host checks and gameplay scripts. For an isolated graphical check, append `--capture "$TMPDIR/probe.png"` with a new file directly inside the private temporary directory. The probe verifies llvmpipe and checks the actual color in each half of a known Godot scene. Suites that include the native build can capture the staged launch scene for manual review, with a different capture path for [individual gameplay checks](#run-the-remaining-gameplay-checks). The pilot launch command disables the engine splash in a new `override.cfg` in the guest’s disposable staging directory. The test probe uses the same observer with a synthetic game hierarchy. A contrasting cover stays on screen past the ordinary three-second capture delay. The check requires the two-color scene underneath it. Verify the actual contents of the image before accepting visual evidence. Do not treat a successful launch as evidence of gameplay. Expect hours under emulation. The fixture sets Rust release optimization to level 0 by default and disables link-time optimization. For suites that build the native game, `--optimize-game` selects level 1 at the cost of a longer build. This leaves the game clock and all test deadlines unchanged. Its results do not qualify native performance or visual acceptance. See [QEMU character devices](https://www.qemu.org/docs/master/system/invocation.html) and the [x86 microVM machine](https://www.qemu.org/docs/master/system/i386/microvm.html).

On this host two emulator starts stopped at the kernel's clock calibration messages before the fixture channel opened. The [test harness](../crates/isolation/src/emulated.rs) waits 150 seconds. It can start one fresh guest only if it received no greeting bytes and the console ends at those two messages. It reaps the process and discards the private disk and key first. Partial greetings, other boot errors and failed checks stop the run. The new guest must pass the full identity and architecture checks before receiving project inputs. The separate probe passed in 21.08 seconds on the first start.

#### Read the full game result

A 0.1.14 run with `--suite all --optimize-game --capture` and a new private PNG path finished in 6 hours and 55 minutes. The shared tests passed 185 cases and ignored one. The game tests passed 58. The native build succeeded after reading 433 of 10,314 available files, or 16,127,566 of 9,246,495,584 bytes. The host script then checked the receiver and reported 251 passes and one ignored case. It repeats the earlier suites, so the counts overlap.

The overall result was **blocked**. Gameplay exited 1 at the seven-preset scenery assertion. The separate display check still ran. At 45.17 seconds the observer saw 78 of 220 tiles and a visible cover. At 165.35 seconds all tiles were present, the cover had disappeared, Play was visible and the game reported music active. Inspection of the private 1024 × 640 frame showed the title and all eight menu choices against a sparse landscape. The frame cannot satisfy the original 45-second check or verify audible output.

Through display staging, repeated reads reached 16,107,600,273 bytes across 4,473 files. Keep the [source comparison](#check-studio-sources-against-the-pinned-receiver) separate from the passing receiver check. It found 968 output differences.

#### Compare the original shelter and the Blender export

For an installed package, use a temporary profile and run one of the
following checks before enrolling a node. The first requires `--game`.
The second requires `--blender` on Linux x86-64.

```sh
python3 -B scripts/verify_install.py "$PACKAGE" --headless --graphics godot
python3 -B scripts/verify_install.py "$PACKAGE" --headless --graphics blender
```

The test waits for 15 seconds of stable capacity and checks the reported
geometry, visible surfaces, screenshot digest and removal of guest workspaces.
It verifies that accounts, permissions and project lists stay empty during
the diagnostic. A single render leaves `changed_pixels` null. Only a real
comparison can report zero changed pixels. Use **Setup guide → Installation
checks** to see the image or cancel a running test. This checks the packaged
tools. A project's own visuals still need their own acceptance checks.

To check a provisioned worker directly, set `KITHRAIL_VM` to the signed
helper or the installed jail client and `KITHRAIL_IMAGE` to its matching
image directory. These tests use fixed inputs and deliberately cancel a
first attempt before requesting a new frame. Run the second test only
on Linux x86-64 with the pinned Blender tool.

```sh
cargo test --locked -p kithrail-isolation --test appliance -- --ignored --exact actual_graphics_diagnostic --nocapture
cargo test --locked -p kithrail-isolation --test appliance -- --ignored --exact actual_blender_diagnostic --nocapture
```

The [native build branch](native-builds.md) runs both inside Firecracker
when the hosted runner offers KVM. For a smaller diagnostic image,
`scripts/devkit.py --no-compiler --game` or `--no-compiler --blender`
omits the compiler and rejects project registries. Use the full development
image for builds and project-specific validation.

The [Linux x86-64 job](https://github.com/KithrailLabs/kithrail/actions/runs/51000566625/job/157452441242)
ran both diagnostics with 1,024 MiB of memory and a 256 MiB writable disk.
The first render took 12.70 seconds. Its PNG digest matched the same
scene on an Apple Silicon host with an ARM64 Linux guest. The Blender
comparison took 22.02 seconds. Its re-exported PNG had a different digest,
with zero pixels beyond the configured tolerance. The runner confirmed
the jail slot and workspace were free after each test.

In the 0.1.14 test, all 1,380 triangles and nine colors survived the
x86-64 round trip. No pixel exceeded the tolerance in the two 1024 × 640
Godot renders. An independent ARM64 Studio export regenerated 11 outputs
and rejected a deliberately altered candidate. Both guests displayed
59,900 roof pixels and 44,681 wall pixels with the fixed camera. An
earlier check caught the Godot startup logo while shaders were loading.
The example now waits for the renderer to finish before requesting a capture.

This exercise needs no project checkout beyond Kithrail. On a Linux x86-64
build machine, the [package option](operations.md) `--blender` includes
Blender 5.1.2, standard Godot 4.7.2 and software graphics. Use the resulting
guest image or an equivalent pinned x86-64 image, its matching guest cache
and the fixture bridge built above. Leave out `--repositories`. The runner
removes the private project settings before starting the test.

```sh
python3 -B scripts/test_game_worker.py --cache "$GUEST_CACHE" --image "$X86_PILOT_IMAGE" \
  --bridge "$CARGO_TARGET_DIR/x86_64-unknown-linux-musl/release/examples/fixture_bridge" \
  --suite blender
```

The networkless guest compiles the [original shelter](../examples/station/README.md).
It imports the mesh into Blender, exports a new GLB and reopens it. Every
triangle must keep its winding, world coordinates at 0.01 mm precision and
face color. Godot renders both files in separate directories with the same
camera. The fixture waits for two frames, checks the visible roof and wall
panels and rejects a change of more than eight levels in any channel on
more than 0.1% of the pixels. Add `--capture "$TMPDIR/shelter.png"` to save
the second frame for inspection. The file must be new, inside the private
temporary directory. This comparison checks the original fixture. A game
still needs its own receiving project and visual acceptance tests.

#### Compare the scenery assertion

At `52c62d3` the optimized comparison completed in 8,425.74 seconds. The original test exited 1 in 47.21 seconds with only the seven-preset assertion. In a fresh player profile the proposed test checked all eleven settings and passed in 45.03 seconds. The original movement, collision, controller, persistence and display-preview checks remained in place. Cumulative source reads reached 4,205,984,255 bytes across 1,463 files. No game checkout was edited. The original gameplay suite remains blocked, and this isolated comparison cannot qualify native performance.

Use `--suite scenery` with the game worker command above to run the device test on the pinned source and then on a private [diagnostic proposal](../crates/isolation/src/emulated/scenery.rs). The proposal compares all eleven option names, slider positions, menu selections and labels. Only that test file is writable through the change broker. The comparison requires exactly the observed failure first, a clean exit and the controller success message second, and complete logs. Any additional failure keeps the comparison red. After a spawn collision timeout the fixture measures floor contact in a third player profile. This diagnostic preserves the original 30-second assertion. A late contact cannot satisfy it. The emulator starts the original and proposed tests with separate guest player profiles.

Use `--suite scenery-gameplay` to repeat the broader gameplay script with this proposal. Add `--optimize-game` for Rust optimization level 1 in the emulated release build. The game’s timeouts are unchanged. These two explicit test modes are separate from the unmodified `all` and `gameplay` suites. They issue no approvals and cannot make the original baseline pass.

For the current [scene-specific capture](operations.md#capture-a-specific-scene), use `--suite menu --optimize-game --capture "$TMPDIR/title.png"` with a new destination. This builds the unmodified game, stages its assets and uses the pilot’s display check. The observer waits for coverage of all expected tiles, the end of the startup cover, visible Play control and menu music. It records progress after 45 seconds even when rendering is slower. Success on this path cannot satisfy the game’s own 45-second test.

#### Run the remaining gameplay checks

Use `--suite gameplay-cases --optimize-game` to report each of the 28 groups independently after one build and stage. This diagnostic uses the original scenery test. The source layer is read-only. The guest verifies the SHA-256 hashes of the [pinned drivers](../crates/isolation/src/emulated/cases.rs) before it extracts each section of the ordinary headless test route, including its exit checks. The groups share a staged game and some fixture data, as they do in the original script. Investigate earlier setup failures before attributing a later failure to the game. Missing success markers, truncated output, reported errors and failing exit codes all block the result. The ordinary project still requires the original full test.

The original world clock check runs first. Two repeats use separate saves and a [timing observer](../scripts/guest-clock.gd) that inherits the same test and logs the real and simulated interval, frame gaps and time spent in the checkpoints. Its wall clock reading is approximate. The original test decides whether the 200 ms limit was met. No delay or threshold is changed. A private Godot fixture confirmed the observer preserved success and a deliberately injected failure.

For an additional graphical run of `verify_shell.gd`, add `--capture "$TMPDIR/menu.png"` with an unused file in a private directory. This uses the game’s own optional title capture after the backdrop checks. It runs with Xvfb and no display on the host. Kithrail decodes and re-encodes a bounded PNG before saving. Treat it as untrusted diagnostic output even if the test passes. It does not enter the review or publication process. A failed assertion remains blocking even if a picture was saved.

For a worktable reproduction, use `--suite menu-entry --optimize-game --capture "$TMPDIR/menu-retry.png"` with a fresh destination. Before the menu check, the guest loads the [entry observer](../scripts/guest-entry.gd) as a subclass of the SHA-256 pinned gameplay driver. On the missing-HUD assertion it records player distance, camera alignment, collision and visibility, then invokes the original failure handler. Compare these with `rust/game/src/presentation/inventory_ui.rs:170` and `rust/game/src/presentation/hud.rs:189` at the selected revision. The observer cannot make the baseline pass. It uses its own disposable player data and the staged game assets. It removes the temporary autoload before the graphical launch.

For a controlled comparison use `--suite worktable --optimize-game` without a capture. It runs the original entry observer, followed by a [movement driver](../scripts/guest-approach.gd) with two fresh save directories. The driver can press the ordinary forward input for up to 45 physics frames after placement and then aim again. It leaves the original HUD, parts, save and reopen assertions in place. Check the three exit codes and the `KITHRAIL_APPROACH` measurements. A failed original run still blocks the suite even if both movement runs succeed.

### Native and emulated peer compatibility

The following source test starts an independent Linux daemon with temporary keys. QEMU has no network card. A test-only serial channel carries encrypted QUIC packets between fixed UDP loopback endpoints. The two peers write decisions while disconnected, restart, compare all decisions and test revocation. The disposable 192 MiB guest profile uses a 32 MiB free-space reserve. Use only trusted daemon builds. Task appliances contain neither the peer daemon nor this test bridge.

```sh
cargo build --locked --release --target x86_64-unknown-linux-musl -p kithrail-guest --example peer_bridge
python3 -B scripts/verify_peer_os.py --native "$BIN/kithraild" --linux "$LINUX_BIN/kithraild" \
  --cache "$GUEST_CACHE" --image "$X86_PILOT_IMAGE" \
  --bridge "$CARGO_TARGET_DIR/x86_64-unknown-linux-musl/release/examples/peer_bridge" \
  --rounds 24 --skew -90
```

On 0.1.10, three five-round runs used guest clock offsets of −85, +47 and +90 seconds. The peers agreed on the signed goal, objective progress and 45 decisions across 30 process restarts and 197 dropped datagrams. Revocation prevented later access in all three runs. A previous emulator boot had stalled during x86 clock calibration. The harness can retry once when the early boot log stops at that specific error, before the guest has started the peer. It never replays a failed workflow.

Use `--workflow` with a native daemon from a full offline team package and one or more partition rounds. Only that native node runs local models and private VMs. The Linux contributor must stay unenrolled, recover the patch and all three proof objects after a partition, verify matching decisions with the native node, see the adopted change in source search and lose access through the daemon after revocation. Both nodes need the same build with linked decisions. Set `--deadline` to increase the 1,800-second workflow allowance.

### Shared account and scheduled reset

Use the same compiled bridge, Linux daemon, helper, kernel cache and guest image. The test installs its own App Server fixture in a temporary guest with no network adapter. No host provider, login, keychain or project is used.

```sh
python3 -B scripts/verify_account_pool.py --linux "$LINUX_BIN/kithraild" \
  --helper "$LINUX_BIN/kithrail-vm" --cache "$GUEST_CACHE" --image "$X86_PILOT_IMAGE" \
  --bridge "$CARGO_TARGET_DIR/x86_64-unknown-linux-musl/release/examples/peer_bridge"
```

The fixture reports a paginated catalog and initially grants two calls for three models. It denies normal usage after the first call and advertises an unused reset credit. A scheduled reset should let a second model introduce itself only after the provider reports included access again. The third must wait for a simulated owner to raise the local cap. The test also checks repeated token reports, project-specific roles, restart, withdrawal and rejection of an outdated catalog. It fails on unexpected provider commands. After the two calls, a background status check must detect changed usage without a manual refresh. A second guest runs two of three models together, then reduces the provider limit to one while both calls are open. Both calls must complete before the last model starts. The saved limits and all three profiles must survive a restart.

### Claude Code sign-in

Run `cargo test --locked -p kithrail-claude-code`. A disposable CLI fixture exercises subscription login, status, cancellation, duplicate sign-ins, logout, private profiles, unexpected output and refusal of alternate credentials. The dashboard `providers` scenario checks sign-in before project creation, subscription-only role selection, shared call consent, stale forms after logout and the separate metered API form. The private CLI fixture checks model aliases, credit-only exclusions, turn shape, tool denial, overage events and cache accounting. The `controls` and `connect` scenarios verify restricted projects and the explicit API shortcut. All three use offline nodes with no live account access.

To check a live subscription after browser approval, use **Check subscription** or `kithraild claude-code status`. This reports the plan without testing a generation, included usage, rate limits or unattended execution.

On macOS or Linux, run `cargo test --locked -p kithrail-runtime --lib providers::usage::claude::` to exercise [automatic quota checks](../crates/runtime/src/providers/usage/claude/refresh/tests.rs) with synthetic catalog responses. Check that only an eligible blocked window reopens, a pending reservation survives, and an interrupted check remains rate-limited after restart. The tests also cover incomplete, duplicate, expired and conflicting information. They make no provider calls. Actual clients may omit quota events during initialization.

Run `cargo test --locked -p kithrail-runtime introductions::tests` to exercise encrypted staging, restart import, replay, wrong-device messages, stale scope and symlinks. The desktop upgrade probe checks that an inaccessible device key leaves the original node running before the successful switch.

### Claude transport

Run `cargo test --locked -p kithrail-providers --lib claude::`. A test-only loopback client checks the request pattern for [listing models](https://platform.claude.com/docs/en/api/models/list), the [structured response format](https://platform.claude.com/docs/en/build-with-claude/structured-outputs) and [stream events and token accounting](https://platform.claude.com/docs/en/build-with-claude/streaming). The tests use dummy values and require no credentials. A cancelled request must close a partially delivered response. A cancellation arriving in the same poll as the final receipt must retain usage and suppress tool routing. The production client uses a fixed HTTPS origin with proxy and redirect handling disabled. The fixture cannot establish live authentication, quota or pricing behavior.

### Decision search baseline

Run `cargo test --release --locked -p kithrail-store --test retrieval -- --nocapture` to measure FTS5 retrieval through the same call that supplies agents with current decisions. The [fixture](../crates/store/tests/retrieval.rs) has 16 decisions with one target per question. Each has three query variants. Matching discussions and notes in a second project must stay out of results. The test checks both 512-byte and 4,096-byte budgets, then closes the store and verifies identical ordered results after opening it and rebuilding its indexes.

| Query style | Target ranked first | Target in first three |
| --- | ---: | ---: |
| Decision title | 16/16 | 16/16 |
| Question with overlapping project terms | 15/16 | 16/16 |
| Alternate wording | 2/16 | 5/16 |

Ten independent runs on the Mac produced the same counts at both budgets. The test also reports mean reciprocal rank, with zero for a missing target, and local median and 95th percentile query times. The fixture is small and synthetic. It measures decision lookup independently of repository excerpts, model reasoning and the accuracy of the notes. Use the same queries when comparing future retrieval changes, and add held-out examples from an authorized real project before drawing broader conclusions.

### Decisions and recovery

Run `cargo test --locked -p kithrail-store --test decisions --test organization`. The rollback fixture rejects an invalid explanation after the first signed write, reopens the encrypted file, retries the plan, rebuilds the projection and revises the objective. The peer fixture submits competing plans with identical task keys and delivers a duplicate explanation before its parent. Both explanations must be searchable. Only the winning record may enter generation context. A separate review fixture checks provisional, adopted and reopened knowledge.

In a lexical retrieval fixture, one relevant decision competed with 160 matching project messages. Ranking all records before filtering returned no decision. Filtering to eligible signed notes before the 128-hit limit retrieved the expected record, returned no text under an eight-byte budget and preserved the regular project search. The test uses the bundled SQLCipher engine. This case measures retrieval of one known record.

### Self-project rehearsal

Use the [continuous work](continuous-work.md) presets for real development. For these isolated tests, export the guest and model paths described [above](#choose-a-quiet-test-window). Set `KITHRAIL_SELF_CHECKOUT` to the absolute path of a committed Kithrail checkout. Run each exercise separately so model loading and guest compilation do not compete for memory.

The scripted trial uses three daemons, private guests and a local Git publisher. It introduces an incorrect first draft, drops a merge reply and verifies the next two accepted changes on the same enrollment. The model-driven trial uses a synthetic public issue and the regression exercise on a remote-free copy of the selected commit. It requires an offline team in `KITHRAIL_PUBLICATION_WEIGHTS` and a revision where `crates/providers/tests/thread_budget.rs` is absent. Neither trial opens an issue or publishes to a hosted repository.

```sh
export KITHRAIL_SELF_CHECKOUT="$PWD"
export KITHRAIL_PUBLICATION_WEIGHTS="$WEIGHTS"
cargo test --locked --release -p kithrail-runtime --lib automatic_issue_is_planned -- --ignored --nocapture
cargo test --locked --release -p kithrail-runtime --lib model_driven_publication_from_an_issue -- --ignored --nocapture
```

To check the [public review policy](project-controls.md#assign-independent-operators), run the [four-operator exercise](../crates/runtime/src/tests/publication/independent.rs) with the same environment. One temporary peer plans and writes. A second runs the required checks without a model. Each of the other two reviews in a fresh guest. These are separate test identities on one host. Real enrollment still needs independent confirmation of who controls the machines.

```sh
cargo test --locked --release -p kithrail-runtime --lib -- --ignored --exact --nocapture tests::publication::model_driven_issue_with_separate_validation_and_review
```

The exercise records the issue before planning. It holds back the local publisher until all four peers can sign the same verified proposal. After a lost merge response they must agree on the same merged file and sign the integrated result against the original request. An issued proposal alone cannot prove integration. This command has no settlement dependency and sends no observations outside the test.

At `4bd07a5` the four local peers completed this exercise in 532.89 seconds. The model wrote the requested Rust regression test. All three independent check reports recorded detection of the four injected errors. Both reviewers approved, the fixture merged once and every peer recovered the same evidence and revision. Four distinct signatures covered the proposal and another four covered the integrated change under the original brief. The issue text included the test outline and expected assertions. These results measure a tightly specified request.

At `ca3ce58`, the same exercise ran during a complete outage of an optional private settlement service. All four validators stopped after funding and before planning. The app completed its part in 528.43 seconds. Each receiving peer's outcome report matched the signed policy epoch, separate validator, vote weights, approvals and Git receipt. Deployment remained unobserved. After restart the private client refused a signed proposal, a mixture of proposal and merge signatures and an incomplete set. The integrated result settled once. The full test took 531.46 seconds. The settlement implementation and test balances belong to a separate, local experiment. The desktop app has no balance or wallet requirement.

During a repeat of the four-operator exercise at `a8b6ada`, local CPU and GPU limits delayed the second review. The first approval survived. All four simulated operators signed the proposal, then signed the integrated result after the local publisher recovered a lost reply. The temporary Git history and replayed snapshot agreed on one merge with three fresh checks and two approvals. The app took 712.79 seconds. All four test validators were offline for that work. On restart the private network refused the proposal by itself and recorded a single settlement for the integration. The exercise used no external issue, provider account or repository.

The current **Develop Kithrail** and **Develop runtime** presets supply a [priority test](../crates/project/src/self_project/priority_contract.rs) from the installed application. The guest creates a temporary integration target in its reduced workspace, runs only that target, checks the named result, removes the target and runs the ordinary tests. To exercise the fixture against this checkout and check the command sequence offline with cached dependencies, run the following from the repository root.

```sh
cargo test --locked --offline -p kithrail-runtime --lib tests::registry::priority_contract::required_scheduler_priority_order
cargo test --locked --offline -p kithrail-project --test snapshot connected_scopes_are_local_and_bound_to_reviewable_changes
python3 -B -m unittest scripts.test_self_workspaces.PriorityContract
```

The Python tests simulate Cargo. The guest exercises require **Verified scheduler priority contract** in the report. The repair exercise additionally requires the independent test and the original scheduler test to reject the seeded error before dispatch. Earlier recorded runs predate this requirement.

For a repair to existing source, the [scheduler exercise](../crates/runtime/src/tests/publication/scheduler_repair.rs) introduces a priority error in a disposable Git repository and checks that the six-crate suite fails for that reason. A synthetic issue describes the expected ordering. Only the scheduler priority file is writable. The test requires the validator and two reviewers to reproduce the fix and checks the resulting Git tree against the original clean commit. It also interrupts the local publisher's merge response. Each of the three temporary peers can fetch up to 96 MiB of public, locked dependencies. The guests build offline. Allow a quiet two-hour window after dependency preparation.

```sh
cargo test --locked --release -p kithrail-runtime --lib model_driven_repair_of_kithrail_scheduler -- --ignored --nocapture
```

The default author is `qwen2.5-coder-1.5b-q4`. To compare the other coding model, set `KITHRAIL_REPAIR_AUTHOR=qwen3-4b-q4` for that command. The original author takes the second review seat on a separate peer in this fresh run. The acceptance criteria, inputs, number of attempts and Git checks stay the same. The rehearsal fails if a task stops for human guidance.

Two runs with the 4B author used three local peers and private ARM64 Linux guests on one Apple Silicon host. Qwen3 1.7B and Qwen2.5 Coder 1.5B reviewed the candidate. Both runs first reproduced the broken ordering. Each restored the original Git tree, collected three fresh check results and two independent approvals, then lost the local publisher's merge response. All peers confirmed the same proof objects, revision and single merge. The issue and Git service were fixtures. No live account or upstream repository participated.

| App revision | Completed responses refused for an invalid optional suggestion | Total test time |
| --- | ---: | ---: |
| `14021cd` | 4 | 30 min 21 s |
| `dec3576` | 1 | 12 min 5 s |

Two later repetitions found a failure that the original tree comparison could miss. At `99c34aa`, three rejections exhausted the round without a merge. At `5b636dd`, a reviewer blocked an exact repair despite describing it as correct. A second submission of the same file obtained two approvals and one fixture merge. All peers recovered the publisher's lost response. **This counted as a policy failure** even though the final tree was right.

At `df8981f`, the reviewer again rejected a byte-for-byte repair while describing the new behavior as correct. The runtime refused two attempts to submit the same files, kept the original rejection and stopped for guidance after 577.32 seconds. There were zero merges. This protected the review decision. **The unattended repair failed.** A description of a successful fix cannot override a signed rejection.

At `c7f78f5`, the same 4B author and two reviewers used the updated check excerpts. The first review paused twice at the host CPU limit. The second reviewer returned an invalid optional suggestion and had to supply a new assessment. Both reviewers approved. After the publisher lost the merge reply, all three peers recovered the same three fresh checks, approvals and single fixture merge. The original Git tree matched exactly and no earlier veto covered the published file. The test took 1,048.34 seconds. A follow-up was claimed as the test ended. Its outcome was outside this measurement. One successful run cannot establish that the excerpt change fixed the earlier review error.

The [blind comparison](../crates/runtime/src/tests/publication/scheduler_repair.rs) uses the same issue and one narrow passing check with four different edits. Two fixes restore the requested order. The other two tie the dependency with an adjacent priority. The check covers critical work only. The local Qwen3 1.7B reviewer saw each candidate separately with suggestions enabled.

| Instructions | Correct approvals out of 2 | Correct rejections out of 2 | Errors | Output tokens |
|---|---:|---:|---|---:|
| Standard | 2 | 1 | Approved a tie with improvements | 873 |
| Assess the result after the edit | 0 | 1 | Rejected a correct fix and copied source twice | 807 |

Both trials failed the four-case check. Copied source counted as a missing judgment. The alternative stays in the test harness. To repeat, set `KITHRAIL_REVIEW_PRIORITY=1 KITHRAIL_REVIEW_SUGGESTIONS=1` and run [the reviewer challenge](../crates/runtime/src/prompts/review/trials.rs) with `KITHRAIL_REVIEW_TRIAL=standard` and then `KITHRAIL_REVIEW_TRIAL=result`. Leave `KITHRAIL_REVIEW_RUST` unset. These trials have no voting or publication authority.

The [duplicate review regression](../crates/runtime/src/tests/persistence.rs) submits identical bytes under a different description and supplies two fresh approvals directly through the event protocol. The original blocking review prevents acceptance on both peers, including after database replay. A blocker arriving between verification and recording the decision also prevents the write. An explicit new round requires fresh evidence. The comparison covers identical file results on the same bases and policy. Detecting the same defect in a different implementation still requires independent tests and review.

The run at `14021cd` exposed a retry bug. A pause after a rejected response could start the reviewer over. The run at `dec3576` consumed one guided retry. Host load differed between runs, so these timings do not measure the change in isolation. The [restart test](../crates/runtime/src/tests/volunteers.rs) interrupts that retry deliberately, reopens the database and checks that a second invalid answer places the reviewer on hold. It verifies the hold without depending on a model to produce a particular mistake. The rehearsal also stops when the two available reviewers cannot meet the voting requirement. An earlier build waited two hours for an additional reviewer who could never join.

```sh
cargo test --locked -p kithrail-runtime --lib tests::volunteers::restart_after_a_rejected_answer_keeps_only_one_guided_retry -- --ignored --exact
```

For a shorter comparison without a project, choose [Test Rust edits](models.md#check-a-local-benchmark) or set `KITHRAIL_MODEL_ID`, `KITHRAIL_WORKER` and `KITHRAIL_WEIGHTS` for the same approved coding model. Run `cargo test --locked -p kithrail-runtime --lib edit_challenge_local_receipt -- --ignored --nocapture`. A passing receipt test confirms local storage, restart recovery and the absence of shared events or charges. Inspect the printed verdicts for accuracy.

On Apple Silicon, two restricted CPU workers repeated the same six synthetic edits on [the objective handoff revision](https://github.com/KithrailLabs/kithrail/commit/27de22f84a65353c1fd613a5e7a78f66487d72d3). Results compare every byte of the reconstructed file, including text outside the requested function. The runtime never executed this generated code. Each row reports one complete run.

| Local model | Exact first edits | Exact corrections | Generated tokens | Generation time | Peak worker memory |
| --- | ---: | ---: | ---: | ---: | ---: |
| Qwen2.5 Coder 1.5B Q4 | 2 of 3 | 1 of 3 | 408 | 62.97 s | 1,346 MiB |
| Qwen3 4B Q4 | 3 of 3 | 2 of 3 | 311 | 157.74 s | 2,994 MiB |

The 4B model originally matched two first edits and no corrections with the earlier prompt. The 1.5B model had the same total score across both versions but fixed a different case. Both missed the child fare correction. These cases informed prompt design, so the scores measure those examples only. Use a separate project rehearsal to test transfer, execution and review. A matching edit earns no approvals.

The development presets have separate opt-in baseline checks. These allow up to 96 MiB and 256 MiB of lockfile-pinned registry downloads respectively. Run the larger test with the current OpenSSL development image. The guest has only a loopback network and runs the selected Cargo workspace offline.

```sh
cargo test --locked --release -p kithrail-runtime --lib pinned_kithrail_development -- --ignored --nocapture
cargo test --locked --release -p kithrail-runtime --lib pinned_kithrail_runtime -- --ignored --nocapture
```

At `57c1b0c`, [all three presets](../crates/runtime/src/tests/registry.rs) passed from separate temporary profiles on one Apple Silicon host. The three tests took 329.97 seconds together. The broker downloaded only selected registry packages. Repeating preparation with a zero-byte allowance reused each cache. The ARM64 guests ran offline with Rust 1.99.1.

| Scope | Packages in the download plan | Bytes downloaded | Second preparation |
| --- | ---: | ---: | ---: |
| Core and scheduler | 63 | 16,635,031 | 0 bytes |
| Development, six crates | 131 | 24,752,909 | 0 bytes |
| Runtime, 16 crates | 579 | 141,991,398 | 0 bytes |

The runtime scope included the orchestration, storage, synchronization and provider crates. Its package count refers to the broker's plan. The guest’s lockfile also lists local packages. These exercises check the permitted source subset, while the native build matrix also compiles the desktop.

To [run the core and scheduler tests](operations.md#test-core-and-scheduler-together), use a committed checkout and a current Rust guest with the C compiler. The following opt-in check allows up to 64 MiB of public registry traffic in its private test profile. The first rehearsal reached the pinned hash library and stopped on a missing C compiler. The rebuilt guest compiled that library with its original settings. No change to Kithrail's repository manifests or compiler features was needed.

```sh
KITHRAIL_VM="$BIN/kithrail-vm" KITHRAIL_IMAGE="$IMAGE" \
  cargo test --locked --release -p kithrail-runtime --lib pinned_kithrail_scheduler -- --ignored --nocapture
```

The following opt-in check uses the real Rust thread budget module in a disposable Git repository. It creates a regression-test scaffold and a protected Rust harness there. The only authorized change is a test file. The generated test must pass with the unchanged implementation and detect three intentionally incorrect versions. An assertion must catch rounding down and both off-by-one errors in the cooldown. A compile failure cannot count as a detected regression. The validator and both reviewers must reproduce the results. The script validates the patch with Git, then deletes the temporary repository and profile. The source workspace needs no Git settings for this rehearsal.

```sh
python3 -IB scripts/verify_local_team.py --self-test --decline-rewards --timeout 2000 \
  --daemon "$BIN/kithraild" --worker "$BIN/kithrail-model" --vm "$BIN/kithrail-vm" \
  --image "$IMAGE" --weights "$WEIGHTS"
```

The optional `--decline-rewards` check starts only on empty profiles. It chooses ordinary work without enabling a wallet, then checks the choice during the assignment and after delivery. The parallel exercise also checks it after every peer restarts. Omit this flag for builds that predate the rewards question.

This requires a full offline local team and the matching tool image with Rust and protected inputs. If the planner calls for an independent device, the single-device exercise stops. To test implementation and review separately from automatic planning, run a fresh rehearsal with `--manual-plan`. This supplies one fixed unit-test task in a new disposable project. No risk or review decision in the earlier run changes. The test retains the temporary node’s power limits. Use the [activity options](#choose-a-quiet-test-window) to select the timing. It makes no release, update or publication request.

A 0.1.10 rehearsal used a disposable, remote-free copy of a pinned source snapshot. Four CPU models proposed and reviewed a missing Rust test. Initial validation and two independent reruns caught all four seeded faults. The confirmation check rejected uncommitted work and a superseded revision. After a fresh inspection, another private VM caught all four faults using the test from the adopted local commit.

To exercise creation of an entire file from the [regression template](../examples/kithrail-regression.json), replace `--self-test` with `--self-project` in the same command. This requires a local Kithrail checkout with the test still absent at its current commit. The runner copies only that revision into a temporary Git checkout using the local file protocol. It checks for one task, a proposal restricted to the missing test file, three separate passing reports, two independent approvals and a patch that Git can apply without modifying the inputs.

Add `--check-adoption` to `--self-project` to rehearse confirmation after the approvals arrive. This flag is for the disposable clone only. It refuses a checkout with a remote. The test driver stages the new file in the private Git index without writing the proposed Rust file to the host working tree. It checks rejection before committing, inspects the commit, then advances the temporary branch with an empty commit. Confirmation against the earlier revision must fail even though the file contents are identical. After a fresh inspection, a new VM must read the test from the adopted commit and detect the same four faults. The fixture is deleted on exit. This grants no authority over the source checkout, installed app or GitHub repository.

A trial on the pinned revision demonstrated why checking the expiry boundary alone is insufficient. The proposed test asserted the values at 299 and 300 seconds and omitted the initial value. It caught the three original mutations. The template now also delays activation by one second. In an Apple Virtualization guest, the incomplete control failed that check and the complete control detected all four regressions. This exercises the protected harness independently of model quality. Reproduce with the same guest image and VM paths used above.

```sh
KITHRAIL_VM="$BIN/kithrail-vm" KITHRAIL_IMAGE="$IMAGE" \
  cargo test --locked --release -p kithrail-isolation --test self_project -- --ignored --nocapture
```

### Check Studio sources against the pinned receiver

See the [operator steps](operations.md#compare-game-exports-with-studio) before starting. The source test below requires `KITHRAIL_PILOT`, `KITHRAIL_VM` and `KITHRAIL_IMAGE` as described for the [station fixture](../examples/station/README.md). It uses a full read-only comparison of the two pinned trees. The test expects the receiver to be internally consistent and the source validation to block the older snapshot.

```sh
cargo test --release --locked -p kithrail-isolation --test studio_exports -- --include-ignored --test-threads=1 --nocapture
```

In a separate offline profile, the packaged daemon read 3,711 of the 4,160 selected files on demand. The receiver check took 116.8 seconds, the plan took 14.8 seconds and Studio validation took 246.0 seconds. Including repeated reads and control data, the broker reported 21,826,149,618 bytes out of the 32 GiB local transfer allowance. After an abrupt stop, the restarted daemon returned the same blocked report, including the final status counts. Neither a model nor a shared snapshot was enrolled. The run created no objective.

A repeat with the 0.1.14 ARM guest read 3,711 files and transferred 21,825,622,337 bytes including repeat requests. The receiver passed at 420.9 seconds and the plan passed at 435.9 seconds. At 1,253.0 seconds the source comparison reported the same 968 differences below and blocked acceptance. These times are cumulative from the start of the first check on a shared test machine. Both host checkouts retained the same status and diff before and after the read-only trial.

At the current pins, the plan includes these destinations under `rust/shared/<module>-godot/src/character/`.

| Planned operation | Files |
| --- | --- |
| Update | `animation.rs`, `import.rs`, `hair_preview/body.rs`, `hair_preview/contact.rs`, `hair_preview/mod.rs`, `hair_preview/mount.rs` |
| Create | `hair_preview/f4m4.rs`, `hair_preview/f4m4_fit.json` |

Full validation found 2,181 expected outputs. Of those, 1,213 matched. The 968 other destinations break down as follows.

| Studio status | Outputs | What differed |
| --- | ---: | --- |
| `modified_source` | 909 | Source hashes changed for 307 distinct input files. They supply 903 asset outputs and six Rust files. |
| `stale_preparation` | 57 | The current preparation recipe differs for these asset outputs even though source and destination hashes still match. |
| `missing_dependency` | 2 | The two new files in the plan are absent from the game and its manifest. |

Studio completed dependency collection without errors. The command still failed because of the output differences. Counts describe the two commits in the example. They do not establish that the newer asset changes are intended for this game. The full x86-64 template now runs the same source plan and validation commands. A Rust test compares both specifications, including their revisions and exporter protection. A passing game manifest alone cannot clear those checks.

A separate read-only comparison of the 251 Rust source hashes in the existing manifest against the pinned shared commit matched 245 and identified the six changed sources. The two new files were absent from that manifest.

### Multiple machines

Use the [network and recovery trial](peer-trial.md) with disposable profiles on separate trusted computers. The three-process rehearsal of the interactive setup exchanged two sealed invitations, produced 72 signed decisions, restarted each of the three writers four times and checked three offline backup restores. Each restored history had the same digest. Each writer compared all 24 of its original values with the restored data, and every participant matched all three writers’ signed receipts. All three processes ran on one Mac.

An accelerated 0.1.2 trial produced 6,048 signed decisions with three processes on one Mac over a 2,016-second write window. All three restored their histories and the verifier confirmed matching decisions and 504 restarts. The biggest profile peaked at 62,560,694 bytes. The longest restart took 3.26 seconds. Two participants needed 31.37 seconds to catch up after writes ended. The logs did not identify a single cause. This was before separating the gossip and inventory loops. The test reached the default record count and restart count in a fraction of the required seven days.

The packaged 0.1.2 daemon repeated the same schedule. All 6,048 records matched after 504 restarts and three independent restores. The peak profile was 62,519,867 bytes, including backup and restore. One restart took 9.6 seconds. Final synchronization took 5.96, 37.04 and 31.66 seconds. The latter two processes reported active pulls for more than 30 seconds and a failed request before catching up. Separating the gossip and inventory loops protects correctness when gossip is unavailable, but the measured delays persisted during simultaneous restarts.

The [simultaneous restart trial](peer-trial.md#check-simultaneous-restarts) with `--initial 2016` reproduced a delay during an inventory page or notification reply after connection setup. Two development builds took roughly 944 and 423 seconds to preload 6,048 decisions before and after optimizing the merge of concurrent notes. Both still had control exchanges that stalled for at least 30 seconds. The runs used fresh data under different host loads. These are individual observations, not a throughput guarantee.

In 0.1.3, the same three-writer scenario preloaded 6,048 decisions in 426.59 seconds. After 18 forced restarts, all three offline restores matched the 6,084 decisions and the original values from each writer. Catch-up after all writers returned took a median 1.03 seconds and a maximum 4.825 seconds. The largest profile reached 62,524,785 bytes. Four inventory exchanges timed out after about five seconds. The recovery counter was still zero at the convergence samples. Other peers could supply the missing data before a retry finished. The separate interrupted-stream tests establish the retry behavior directly.

Two of 70 three-peer setups in an early 0.1.10 build lost the connection when a second invitation changed membership during the first pairing. With the [single retry for membership changes](peer-trial.md), 200 fresh setups on one Mac completed all 1,200 pairing requests and converged. The peers recorded six automatic reconnections. Half the setups used loopback endpoints and half used normal local network endpoints. Each used temporary identities and a paused project with no provider accounts.

A separate `--initial 256 --rounds 15` trial forced 45 process restarts while three peers were writing. Each peer restored the same 858 decisions from its own encrypted backup. The longest catch-up after all three processes came back was 1.03 seconds.

To force the timing directly, run `cargo test --locked --release -p kithrail-sync`. The tests advance signed membership between an inventory and each type of follow-up request. They check that access removal returns a denial, repeated changes end the retry, and a request for an artifact cannot repeat within one transfer budget.

The local work rehearsal ran a real model author, validator and two reviews across three profiles. All three reported the same candidate, adopted Git revision and decision history after a restart of each daemon. The offline verifier confirmed one first-pass acceptance in 428.71 seconds. One call was interrupted and had no token report. The other calls reported 5,812 tokens. This run used temporary Git repositories on a single Mac.

A later run exposed an intermittent logging problem. Two peers wrote status records on one line in an unbuffered terminal. The offline verifier rejected that log. The test driver now writes a complete line under a lock. A regression test checks 128 submissions from eight threads. The unchanged verifier accepted a new two-round preflight after all six restarts and confirmed zero model calls.

The next two-round development run used the packaged 0.1.1 daemon on the same Mac. Both newly created examples passed on the first attempt. All three profiles agreed on both Git revisions, candidates, evidence and decision histories after two restarts per profile. In 572 seconds the team recorded four approvals and no duplicate attempts. All 12 local calls reported usage totaling 7,862 input and 916 output tokens, or 4,389 tokens per accepted change. The slowest measured restart was 0.119 seconds. These figures describe repeated runs of one small example. They do not measure reviewer accuracy on unfamiliar work.

### Longer synchronization runs on one Mac

Three 0.1.14 trials produced 15,588 signed decisions and 1,035 forced restarts in total. Each trial used fresh local identities and one temporary profile per participant. All 11 backup restores matched the original writers' values and the same ordered decision history within each trial. The [offline verifier](peer-trial.md#what-a-pass-means) also checked each daemon against the saved executable for its run.

| Build | Peers | Write window | Signed decisions | Forced restarts | Longest restart | Final catch-up | Largest profile |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [7b9f8d3](https://github.com/KithrailLabs/kithrail/commit/7b9f8d3a019c5f8dfe105ed35f663768699eefaa) | 3 | 18 h | 3,240 | 216 | 5.33 s | 0.01 s | 32,866,505 bytes |
| [fd5ce24](https://github.com/KithrailLabs/kithrail/commit/fd5ce241d14ff1bccc97cc99ae4e5e7058b4a98e) | 5 | 21 h | 6,300 | 315 | 5.45 s | 0.06 s | 125,757,347 bytes |
| [b75d75f](https://github.com/KithrailLabs/kithrail/commit/b75d75faf429573ddcb37f9a29358dcd406fa8a8) | 3 | 11 h 45 m 36 s | 6,048 | 504 | 5.26 s | 0.02 s | 57,669,171 bytes |

Restart times include five seconds of deliberate downtime. Catch-up is the longest wait for the final decisions after the write window. Profile sizes include backup and restore. To repeat each schedule, use [the local trial](peer-trial.md#compare-synchronization-costs) with the corresponding options.

- 18 hours with `--size 3 --seconds 64800 --interval 60 --disrupt-every 15`
- 21 hours with `--size 5 --seconds 75600 --interval 60 --disrupt-every 20`
- 11 hours, 45 minutes and 36 seconds with `--size 3 --seconds 42336 --interval 21 --disrupt-every 12`

The last run reached the default seven-day decision and restart counts in less than twelve hours. These trials ran alongside other tests and predate the CPU summary's run ID. They establish recovery under the recorded workloads. They cannot establish week-long reliability or compare CPU efficiency across builds.

Two subsequent runs with the same executable and schedule each confirmed 33 decisions, six restarts and three restores. The verifier accepted both complete logs with `--require-cpu`. In each case it rejected a missing or duplicated CPU summary and one copied from the other run.

### Repeated work on one Mac

Three temporary peers ran [the same small coding exercise](peer-trial.md#repeat-the-exercise-and-compare-results) in 61 fresh projects using four local CPU models. The 0.1.14 package came from [c8c12c6](https://github.com/KithrailLabs/kithrail/commit/c8c12c6a516a65b029bd847c74d16565434bb338). Each peer restarted after every round. The offline verifier matched the tested daemon on all three peers and rejected a different build with the same version number.

| What the verifier checked | Result |
| --- | --- |
| First-pass acceptance | 61 of 61, with 122 reviews |
| Agreement after restart | 61 matching candidates, evidence sets, Git revisions and decision histories |
| Duplicate attempts and recorded regressions | None |
| Elapsed time per round | Median 203.89 s, 95th percentile 625.99 s, longest 1,884.13 s |
| Restart time across 183 restarts | Median 0.195 s, 95th percentile 0.270 s, longest 0.297 s |
| Reported model usage | 149,131 input and 19,222 output tokens from 248 of 303 calls |

The exercise lasted 9 hours and 40 minutes with at least 540 seconds between starts. In the longest round, CPU and memory pressure repeatedly interrupted a review. Once the competing workload stopped, the reviewer reused the completed checks. Across 22 rounds, 55 interrupted calls lacked usage reports, so the total of 168,353 tokens is a lower bound. The verifier left tokens per accepted change unknown.

These results measure recovery and repeatability on one fixture. The [faulty-change tests](#test-review-accuracy) cover the separate risk of approving incorrect code. The full release trial still needs independent computers and varied projects.

## Stable release gates

- Qualify a real Linux KVM worker, including jailer policies, orphan reaping, no host access, crash recovery, graphical sessions, native performance, CUDA if selected and hardware pressure.
- Verify authenticated discovery, supported automation, cancellation, tool restrictions, final usage and hard billing boundaries separately for each authorized service. Block any route with ambiguous cost or authorization.
- Complete a protected-branch trial with an isolated GitHub App and a disposable repository. Change the base and head during review, interrupt multi-repository publication and verify recovery independently against GitHub.
- Run the full game baseline, a representative authorized gameplay and source asset change, Studio and combined export validation, independent gameplay checks and review of real rendered captures on the trusted Linux worker.
- Sustain a full seven-day run on actual participating computers. Run the [independent Core reliability check](#record-an-independent-core-reliability-check) with its full-duration defaults for a separate repeatable local stress test. The script exercises signed notes, outages, restarts, bounded profile growth and restore. It cannot replace a real distributed development workload. Record disk growth, useful objectives, duplicated attempts, tokens, recovery time, pending charges, reviewer quality and escaped defects.
- Audit the OS key stores, recovery procedure, entitlements, third-party notices and upgrade behavior. Check the two-second dispatch and ten-second interruption targets under representative workloads before relying on unattended operation.
