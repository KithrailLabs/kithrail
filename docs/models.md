# Find the right local models

## Set license rules first

**Resources → Model licenses** controls this computer. **Projects → Project model licenses** controls the shared project. Choose **MIT only** for an exact MIT requirement, select individual licenses, or choose **Clear all** to exclude every local model in that scope.

Both lists must allow the weights. If the computer allows MIT and Apache-2.0 and a project allows only MIT, a cached Apache-2.0 model cannot take work for that project. If another computer joins, the same signed project rule applies there alongside its owner’s rules. A project cannot broaden a computer’s permissions.

| Decision | What changes |
| --- | --- |
| Computer | Local import, provisioning, diagnostic tests, recommendations and execution follow the new list. Disallowed local workers are interrupted. Cached files stay on disk. |
| Project | The authorized publisher creates a signed specification revision. Review each device’s enrollment again. Earlier approvals do not automatically carry over. |
| New project | Choose licenses during setup or include `allowed_model_licenses` in the specification. An explicit empty array disables all local weights. |
| Hosted provider | The project still controls eligible providers. Provider terms, access and billing are separate from these weight checks. |

New computers and projects without an explicit list default to **Apache-2.0** and **MIT**. The other available identifiers are **BSD-2-Clause**, **BSD-3-Clause**, **ISC**, **CC0-1.0**, **CC-BY-4.0** and **CC-BY-NC-4.0**. The last one is [noncommercial](https://creativecommons.org/licenses/by-nc/4.0/). Leave it unselected for commercial work. Each entry is an exact identifier. No wildcard, license family or fallback broadens a selection.

An identifier alone cannot establish provenance, commercial rights or what terms apply to your use, data or outputs. Review the original model card, weight terms, notices and any applicable upstream conditions. If you need a license the control cannot identify, keep those weights out of the project until you have reviewed them. A trusted peer’s administrator can misreport what runs on that device. Choose peers accordingly.

## Find models for my team

Open **Workforce → Find models for my team**. Review the proposed downloads, license identifiers, memory estimates and reasons for the selections. Approve the project inputs and choose **Enable local team**. Use **One model** to pick a particular model instead.

The picker checks RAM for one model at a time after setting aside your free memory reserve and the task guest. Among teams that can fill the same number of seats, it prefers one that fits the latest reading. If every team of that size needs more memory, you can still save one for later. The warning shows how much more free RAM its largest model needs to run alongside the guest. A new reading can clear the warning. The proposed downloads stay fixed until you reopen the list. The scheduler checks resources again before it starts work.

For routine changes on a private project, Kithrail first checks whether an author and two reviewers fit. It ranks combinations that can fill those seats before considering smaller teams. A cached file costs no extra download space. Two copies of the same weights only fill one suggested local seat. If a smaller team is all that fits, the dialog shows how many additional reviewers the proposed models and online peers would need. A connected provider can cover a gap. When disk space alone could close it, the dialog also shows how much to free before downloading. Reopen the picker to recalculate the mix. Public projects still require independent operators.

The recommendation starts with the signed catalog and verified imports on this device. It reserves room for a private guest, applies both license lists and considers available disk space. It checks recent connections to trusted peers, their existing reviewer coverage and relevant project outcomes. An offline peer's history can inform a recommendation, but that peer stops counting toward current coverage. A peer that has fallen behind on synchronization or lost its grant cannot fill a gap.

**Intelligence → Capability gaps** uses the same selections. It only offers a setup card when the model can help with a missing role. Retired agents keep their history and stop counting toward current coverage. Local roles require an active registration, an allowed route and available capacity for directed work. Remote roles are based on recently synchronized, authorized agents on trusted peers. Their current budgets remain private. The presence of a reviewer does not guarantee enough independent votes for a particular change.

If a report is missing, a review test flags an unsafe approval or a comparison scan is incomplete, the corresponding model can disappear from both recommendation lists. Check **Model reports** and **Resources → Local model discovery**. A restriction on automatic recommendations does not change a previously approved execution grant. Use the [review rule](#retest-an-installed-model-privately) to require current local evidence before dispatching reviews.

A fresh model can start with a small preference for a type of work. Successful assignments, validated outputs and regression history gradually matter more. A specialty never locks an agent into a job. Project access, provider terms, available resources, independent review and guest compatibility still decide eligibility. Existing restricted grants stay scoped until you explicitly update them. Proposing improvements while idle is a separate choice from looking for new models.

## Recover a local installation

If a download or import stops in the middle, restart the node or retry the install. Kithrail can reclaim an abandoned copy when its private journal and file identity match and no process holds the lease. It leaves active transfers, completed weights, unrelated files and ambiguous leftovers alone. A retry starts a new copy. Signed discovery trials have their own recovery records.

The dashboard checks file type and size to show availability. Setup verifies the approved digest before it uses a file. If a catalog copy is damaged, setup can use another verified copy of exactly those weights, including the copy bundled with the app. A missing or corrupt import requires the approved weights in the private cache. The app keeps the suspect file intact and reports a verification failure if no matching copy is available. Recheck the original source and license before importing again.

## Check a local benchmark

In **Intelligence**, use **Run benchmark** for classification, reasoning, code and tool choice. Use **Test review accuracy** to see how a model handles seven small changes, including four with defects. Each review requires a decision and a citation. Expand **Test conditions** to compare the weight digest, license, CPU or GPU setting, thread count, system, output limit and test suite. Imported license documents and prompt formats have their own digests when available.

Before using a saved result, the node checks for one answer per question in the current suite. It recomputes the review score and false approvals from the seven individual judgments and checks the original output limit. A missing, duplicated or mismatched result contributes no score. Run the affected benchmark again to replace an incomplete record. Other models and projects keep their own evidence.

A model that approves even one known defect moves down the local review queue. A six-out-of-seven result with one false approval therefore ranks below the same result with one uncertain response, all else equal. The benchmark cannot change review permission, the number of required approvals or a candidate's frozen voting weights.

**Agent performance** shows how often each agent approved a defective change in resolved project reviews. A newly confirmed defect or a reopened change updates this history. A mandatory check that stopped a review before prompting the model earns its own credit. It cannot teach the scheduler that the model spotted the error.

For scheduling, each reviewer starts with their historical voting weight for this candidate. The local node subtracts up to 400 points, the width of the historical weight range. Each false approval in the four defective examples initially costs 100 points. Each resolved project review where rejection was correct adds one more case to the denominator. Each false approval adds one to the numerator. Without a benchmark the four initial slots contribute no misses.

Withholding approval on four changes that later regress halves the effect of the initial sample. Approving a hundred good changes cannot dilute the false approval rate. A reviewer who requested more evidence withheld approval. That alone earns no credit for a confirmed finding. The usual priority, visual capability preference, independence, budget and resource checks still apply.

Choose **Test Rust edits** on a local model with an implementation grant to compare three first edits with three corrections. Each correction includes a staged draft, the original function and a failed assertion or example. The broker applies the proposed function to a synthetic file in memory and compares the complete result byte for byte. No generated code runs. A different edit can be valid even when it misses this exact result.

Open **Inspect six sample edits** for the individual outcomes. The node keeps verdicts, test conditions, output token counts, elapsed generation time and reported peak memory. It discards the generated text. A partial or interrupted run leaves the previous complete report in place. The report stays on this computer.

An eligible bid for Rust work uses the first-edit result when starting fresh and the correction result when revisiting a rejected candidate on the same inputs. Other checkpoints receive neither adjustment. A task qualifies when its domain is Rust or its title names a Rust source file. Each group can change the bid multiplier by at most 0.0288 before the scheduler accounts for project experience. Open **Eligible local bids** to see which result applied. This test cannot change task priority, grants, spending limits, required checks or votes.

The node only applies a report under matching conditions. Moving identical weights to a different cache keeps the match. Changing the file, terms, formatter, active test suite, thread count, CPU or GPU setting, system architecture or effective output limit requires a fresh test to inform that ranking. Prior name-only results stay private and no longer count. Filling missing scores automatically requires a separate opt-in.

### Fill missing scores during spare time

Local skill scores apply to the tested weights, evaluation suite, Core version, operating system and CPU architecture. A recorded hardware change also retires the previous measurements. An old score with unknown conditions cannot qualify a reviewer. A previous unsafe approval still blocks that reviewer until a fresh review test clears the warning. The model can keep using separately approved skills.

In **Control center → Edit limits**, set **Automatic tests per 24 hours**. Start with **1** if you want to measure how long a suite takes on this computer. Zero disables new automatic tests. You can also run `kithraild concurrency --idle-benchmarks 1` on a headless node. This changes only the test limit. The node still needs active contributions and a connected local agent with current project access.

When the queue has no runnable work, Kithrail checks for missing review scores on trusted reviewers, then Rust edit scores on implementers, then general skills. Each suite uses several synthetic examples. It uses the existing local weights, license choices, focus, hours, inactivity, power and resource settings. Temporary volunteer offers never opt you in. These tests share no project material, download no models and use no subscription or API allowance. A valid matching report can serve more than one project on the same computer.

The limit counts **starts** on this device over the preceding 24 hours. An interruption or restart keeps the reservation. The same model and test conditions qualify at most once during that window. When eligible work arrives, the automatic test yields and the scheduler checks capacity again. Manual tests remain available separately. Reducing the limit stops a running automatic test. Reopen **Edit limits** to see recent starts and when a full limit will free a slot.

## Compare outcomes with usage

Open **Intelligence → Model usage on this node** for the selected project. Each entry shows one agent and activity on this device. Compare similar work. A long implementation can need many calls even when the first attempt succeeds.

- **Implementing** counts accepted results. Reopening a change removes its acceptance.
- **Reviewing** counts model judgments supported by a subsequent outcome. An unconfirmed objection has no grade. A regression can change an earlier grade.
- **Confirmed test rejections** count failed checks verified independently. These retain agent credit even when a check stopped the review before the model saw a prompt. A dispute suspends the credit until resolution. These rejections stay separate from the model’s accuracy and future performance estimates.

Two accepted results across eight recorded implementation calls give 25 acceptances per 100 calls. Failed and interrupted calls stay in the denominator. The dashboard omits the rate when nothing has been assessed or the number of assessed outcomes exceeds the recorded calls. It omits tokens per success when any call lacks a token count. These project totals can span different allowance windows. Account aliases, resets, charge reservations and spending authority stay in the local billing ledger.

## Background discovery

Once one local model is connected, open **Resources → Local model discovery**. The switch is off until you save preferences for this project on this computer. Saving discovery settings alone leaves paused contributions paused. No subscription, billing account or additional monetary allowance is needed.

1. Choose up to six exact public Hugging Face publisher account names. Review **Model licenses**, the cumulative weight allowance, the per-file ceiling and the maximum number of additions. All publishers in a declared base-model chain must be included.
2. Leave **Occasionally sample recent releases** selected for periodic exploration. The node samples recently updated repositories, including new releases, even if the team is doing well. **Independently retest** lets verified peer comparisons influence the choice. Those two options share an extra weekly opportunity. Normal gap searches run independently.
3. Choose whether successful trials may connect automatically to this project. Otherwise the weights stay in the private cache. Connecting an agent gives it the same normal work eligibility as other local models in this project. It still needs to introduce itself and follows contribution limits. Idle proposals, publication authority and access to other projects are excluded.
4. On trusted execution nodes, separately opt into **Share signed trial reports**. Each report carries a device ID, time, task category, suite digest, public source, revision, file and license identifiers, comparison scores, elapsed generation time and peak memory. It carries no responses, local paths, model files, credentials or private inputs. A shared report stays in the signed project history.

### When a test runs

Project work comes first. Desktop trials require ten minutes of inactivity and AC power, even when ordinary work is allowed while active. Headless nodes follow their configured activity policy and still require AC power. The node checks focus, schedule, resource reserves and current consent, interrupts comparisons when work needs the slot, and spaces public scans by at least six hours. Project or license changes can require renewed approval. **Turn off trials** stops further comparisons. Withdraw previously connected models separately through local access settings.

If a model comparison is using the memory a project needs, the scheduler can interrupt that comparison. It estimates the recoverable amount from the drop in free memory since testing began, capped at the model’s memory estimate. A download contributes no memory to that estimate. The job waits for the comparison to stop and for a new capacity check before starting.

Kithrail measures the strongest eligible local alternative before trying a challenger. A weak track record on multiple real assignments has priority over a cold start. Six fixed questions screen each skill. A new model must solve at least five, strictly improve the local result and avoid unsafe review approvals. These checks give a small scheduling preference and never count as completed tasks or independent reviews. The geometry test checks numeric coordinates and surface normals. It cannot assess the quality of artwork, topology, animation or rendering.

**Project reports** shows recent results from trusted devices running the same test suite. Kithrail checks the signature, project, age and test conditions. It counts one result per device or verified operator for a file, source history, suite and skill. Tied or negative results cannot trigger a referral. A report cannot choose a download URL, grant permission or skip a local test.

If an independent report names a base model publisher outside your list, Kithrail skips that comparison before scheduling a retest. Other eligible comparisons can still run. Open **Model and test details** to review the reported sources. Older reports may lack these details. Kithrail checks the full declared source chain and license terms again before downloading any weights.

Automatic discovery skips weights already in this computer’s signed catalog or authorized imports, even if a different project imported them under another name. A catalog match alone does not mean the file is installed. For an eligible model already connected to this project, use [Private test](#retest-an-installed-model-privately) to check it locally.

An unsafe approval suspends automatic recommendations for the same weight digest in this project, including cached copies under other names. A missing signed report pauses selection of the matching weights until the evidence arrives. An incomplete evidence scan suspends recommendations while it is incomplete. Team setup checks again before enrollment, including after downloads. Existing assignments stay in place. Review the warning and its evidence in **Resources → Project reports** before choosing a model manually.

Withdrawing a report leaves its warning visible. To resolve it, record two fresh, independent comparisons on the same inputs and have the authorized maintainer sign the resolution. Replaying older results cannot clear the warning.

### Retest an installed model privately

Open **Resources → Test an installed model**. Select an eligible local model connected to this project and a skill, review the details and queue one test. The daemon saves the request locally for up to 24 hours. This action works without permission to download other models, publish reports or connect providers. It uses one or two CPU threads within the connected worker's limit. It sends six synthetic questions to a restricted inference process. No project files, model code, account credentials or review grants go to the worker.

The panel shows the current wait and expiration time. Contributions must be enabled. A desktop needs at least ten idle minutes or the configured inactivity interval if longer. Headless Linux can omit inactivity with the explicit headless option. AC power, focus, memory, storage and thermal limits still apply. The daemon checks about every 30 seconds. A project assignment takes priority. The owner can cancel either a queued or a running test. A pending request can survive a restart. A test interrupted after it started requires a new request. The automatic daily benchmark allowance is separate.

The local team picker uses these results as initial evidence. A private unsafe approval suspends automatic recommendations and automatic adoption on this computer for matching weights under any file name. The warning survives a retag, a different skill and a weak review retest. A fresh review with at least five of six correct and no unsafe approvals can lift the private hold. The latest unsafe sample remains visible with its test conditions when available. Shared project warnings still require the independent process above. Existing assignments and manually granted capabilities remain unchanged. Use the agent controls to pause a model immediately.

For headless use, read `retest.expected` and a local `retest.models[].binding` from the project status. Get a fresh revision before cancelling. Requests with stale revisions are rejected.

```sh
kithraild model-trials show "$PROJECT"
kithraild model-trials retest "$PROJECT" --binding "$LOCAL" --skill review --expected "$REVISION"
kithraild model-trials show "$PROJECT"
kithraild model-trials cancel-retest "$PROJECT" --expected "$CURRENT_REVISION"
```

### Require passing local review tests on a project

Open **Resources → Local model discovery → Private test**. The panel distinguishes permission to implement a change from permission to review one. For each installed, eligible model it shows the latest review result, the next step and how the local rule affects its grants. The count covers review grants on this computer. It does not count independent operator groups or promise that a reviewer is available now.

Existing teams keep their current manual grants by default. Choose **Require a passing review test** and confirm **Apply review rule** to restrict local review on this computer for the selected project. Kithrail stops unqualified reviews in progress and excludes those agents from its estimate of local review capacity. Their other authorized work remains eligible. Existing votes, permission to implement changes, guest validation and other computers are unchanged. Every review still needs the project's independent authority, evidence and resource checks.

The rule requires a complete private CPU review test on the same weights with at least five correct answers, no unsafe approvals and matching recorded hardware, runtime, license, test suite and CPU test thread count. A passing score without its original conditions requires a new test. A project warning or missing comparison evidence also blocks review. Open the comparison to request independent retests when a shared warning remains. The CPU test cannot certify a different inference backend or prove that all future answers will be correct.

For stricter screening, run **Intelligence → Local benchmarks → Test review accuracy** or **Retest reviewer** for each reviewer. A pass requires six correct decisions across seven code changes, including clear rejection of all four defects. Return to **Private test**, choose **Require both review tests** and confirm **Apply review rule**. Enabling this rule starts neither test.

On a headless node, use `retest.expected` from `model-trials show` as `REVISION`. To require the private CPU test alone, run the following commands.

```sh
kithraild model-trials show "$PROJECT"
kithraild model-trials review-policy "$PROJECT" --require-pass true --expected "$REVISION"
```

To require both tests, use `kithraild model-trials require-both-review-tests "$PROJECT" --expected "$REVISION"` instead. To return to the existing manual grants, use `review-policy` with `--require-pass false`. Get a fresh revision before each change. Changing this rule cannot clear warning history or enable automatic selection of unsafe weights.

### What stays on this computer

**On this device** shows the last 12 reservations, skipped candidates from the most recent scan and the models retained. **View license history** opens the pinned source revisions, file digests and full terms for retained weights, including the declared base models. Stored notices are plain text. If the public card, tags and license text disagree, the terms are unclear, or different upstream licenses cannot be represented together, automatic discovery skips the candidate. Publishers can omit upstream conditions. Review the provenance and intended use before including a publisher.

The weight allowance is cumulative across restarts, edits and disabling discovery for this project. A transfer counts at its full size before it begins, even if interrupted or discarded. The allowance ranges from 64 MiB to 64 GiB, with at most 16 GiB per file and one to eight additions. Public metadata is separate, limited to 32 requests and 8 MiB per scan. Discovery stops at 128 distinct weight reservations per project or a full import cache. Existing models stay in place. The allowlist and byte ceilings apply even when a trusted peer recommends the model.

## Bring an Ollama model into Rust

1. Open **Resources → Import from Ollama**. Choose **Scan Ollama library** or **Choose models folder**. Select the folder containing the manifests and blobs. The daemon looks for `OLLAMA_MODELS`, then `~/.ollama/models`, then the [Linux service location](https://docs.ollama.com/faq#where-are-models-stored) if present.
2. Choose the exact local tag. Check its architecture, memory estimate, weight size, SHA-256 and identified license. **Read license text** displays the manifest’s verified terms when available. Unavailable tags include a reason.
3. After reviewing the source and license, confirm your intended use and choose **Import**. Kithrail checks the manifest, sizes and full weight hash before admitting the copy to the local cache. A changed tag needs a fresh scan. You can cancel during the copy.
4. Choose **Test in Rust** for a short CPU check with a fixed prompt. The check uses no project data. It can use resources immediately. A reply proves that the local worker can load the model and generate a structured response. Judge its coding and review quality separately.
5. Open **Connect to project** and review the repository access and machine limits before enrolling the model. You can also import from **Find models for my team → One model**. Import and testing alone grant no project permissions.

Ollama can stay closed. Kithrail uses the existing GGUF format directly in its restricted [mistral.rs worker](../workers/inference). It copies weights into its own cache. It does not run an Ollama service, use an account, execute a Modelfile, carry over system prompts, install model-supplied programs or change your Ollama library. If the original library moves, a verified copy can still run. Re-import missing local weights from a trusted copy.

On macOS, offline and Ollama imports of 256 MiB or more can use an independent [copy-on-write clone](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/man/man2/clonefile.2) on the same volume. Kithrail uses [Apple’s clone options](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/clonefile.h) to leave source ownership and access lists behind. Unsupported volumes, file flags or extended attributes other than `com.apple.provenance` trigger a regular byte copy. Both paths check the full SHA-256 digest and count the full model size against your limits. Later writes can require additional disk space.

The device signs a local receipt for the selected weight digest, metadata, license evidence and manifest. A different tag for the same bytes reuses the weight identity. Exact matches to the bundled catalog keep their original capabilities. For other imports the shared model identifier uses the architecture and a digest prefix. Local aliases, manifest paths, receipts and license files stay on the importing device. Shared agent records include the model identifier, family and declared weight license. Each peer needs its own permitted copy.

## Compatibility

This version accepts a single local text GGUF v2 or v3 with a supported embedded tokenizer and chat template. It checks the architecture tags `llama`, `mistral3`, `phi2`, `phi3`, `qwen2`, `qwen3`, `qwen3moe` and `starcoder2`. The context allowance is at most 8,192 tokens. The first scan checks metadata, tensor descriptors and estimated capacity. Individual quantizations and tokenizer layouts can still fail the native test.

| If you see | What to check |
| --- | --- |
| No local weights or multiple variants | Select one downloaded tag for one standalone quantization. A hosted-only tag cannot be imported. |
| Projector, adapter, separate tensors or embedding model | Choose a standalone text chat GGUF with its tokenizer and template in the file. |
| Missing, conflicting or unidentified terms | Review the original distribution. For an import outside the signed catalog the manifest needs complete recognizable license text. A tag, URL or SPDX label alone is insufficient. |
| License blocked | Check both the computer and project lists. A private diagnostic follows the computer’s policy. |
| Memory or storage | Allow room for the model, context, worker, guest and owner reserves. Choose smaller weights if necessary. |
| Digest or metadata changed | Inspect the source and rescan. Kithrail never follows a new tag silently. |

Text matching uses [SPDX license-list-data v3.25.0](https://github.com/spdx/license-list-data/tree/v3.25.0/text) with whitespace normalization and a small set of recognized notice formats. Some valid variants, combined expressions, translations and custom model licenses will be declined. The comparison checks supplied terms. A mislabeled artifact can still be misrepresented by its distributor. Only use libraries you trust. An explicit project list also requires a license declaration for older local agents. Reconnect them using an updated worker.

## Slow local responses

A local model has up to ten minutes after loading to start answering. When it sends a valid text fragment, the worker can wait up to 90 seconds from that fragment if this extends the original deadline. Generation always stops after 15 minutes. An incomplete stream cannot supply a result or approve a change. These timers apply only to local generation. Activity, CPU, memory, thermal and cancellation controls can interrupt it sooner.

## Headless setup

With the node running, inspect the current settings. For each change, use the `expected` value for that scope. Each set command replaces the whole list. This example deliberately restricts the project to MIT. It excludes all four current signed catalog models, which use Apache-2.0.

```sh
kithraild licenses show
kithraild licenses set --expected "$COMPUTER_REV" --allow MIT --allow Apache-2.0
kithraild licenses show --project "$PROJECT"
kithraild licenses set --project "$PROJECT" --expected "$PROJECT_REV" --allow MIT
```

To use those catalog models, include `--allow Apache-2.0` in both lists only if your license requirements permit it. Use `--deny-all` in place of the `--allow` options to exclude all open weights. A project license change creates a signed revision. Review the new scope and [re-enroll each device](operations.md#headless-enrollment).

For a local tag, use the exact `reference` and `expected` from the scan. The import approval fingerprint includes more than the file digest. Run the import only if the reviewed terms permit your intended use.

```sh
kithraild ollama list --library "$LIBRARY"
kithraild ollama terms "$TAG" --library "$LIBRARY" --expected "$PIN"
kithraild ollama import "$TAG" --library "$LIBRARY" --expected "$PIN" --accept-license
kithraild ollama imported
kithraild ollama test "$MODEL_ID"
```

The optional `--quota-mib` adds a size ceiling to one import. The node also checks the owner’s free-space reserve. There is a limit of 128 imported model identities per profile. See [project enrollment](operations.md#headless-enrollment) for automatic task matching and [project focus](focus.md) to divide starts across projects.

For background discovery, first check `workers` in `kithraild scope "$PROJECT"`. Comparisons need a connected local model eligible for the skill being tested. The following example permits occasional samples from Qwen and independent retests. Both license lists still apply. It leaves automatic connection and report publication off. Use the current `expected` value from `model-trials show` for each change.

```sh
kithraild model-trials show "$PROJECT"
kithraild model-trials set "$PROJECT" --expected "$REVISION" --publisher Qwen \
  --budget-mib 4096 --max-file-mib 1536 --keep 2 --explore --try-reports
kithraild model-trials show "$PROJECT"
kithraild model-trials terms "$RETAINED_MODEL_ID"
kithraild model-trials disable "$PROJECT" --expected "$UPDATED_REVISION"
```

Each set replaces the optional permissions. Add `--auto-connect` for project access after a successful trial. Add `--share-reports` to publish comparisons. Neither permission is implied by `--explore` or `--try-reports`.
