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

The recommendation starts with the signed catalog and verified imports on this device. It reserves room for a private guest, applies both license lists and considers available disk space. It checks recent connections to trusted peers, their existing reviewer coverage and relevant project outcomes. An offline peer's history can inform a recommendation, but that peer stops counting toward current coverage. A peer that has fallen behind on synchronization or lost its grant cannot fill a gap.

A fresh model can start with a small preference for a type of work. Successful assignments, validated outputs and regression history gradually matter more. A specialty never locks an agent into a job. Project access, provider terms, available resources, independent review and guest compatibility still decide eligibility. Existing restricted grants stay scoped until you explicitly update them. Proposing improvements while idle is a separate choice from looking for new models.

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

The node only applies a report under matching conditions. Moving identical weights to a different cache keeps the match. Changing the file, terms, formatter, active test suite, thread count, CPU or GPU setting, system architecture or effective output limit requires a fresh test to inform that ranking. Prior name-only results stay private and no longer count. No test starts automatically because a measurement is missing.

### Fill missing scores during spare time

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

Kithrail measures the strongest eligible local alternative before trying a challenger. A weak track record on multiple real assignments has priority over a cold start. Six fixed questions screen each skill. A new model must solve at least five, strictly improve the local result and avoid unsafe review approvals. These checks give a small scheduling preference and never count as completed tasks or independent reviews. The geometry test checks numeric coordinates and surface normals. It cannot assess the quality of artwork, topology, animation or rendering.

**Project reports** shows recent results from trusted devices running the same test suite. Kithrail checks the signature, project, age and test conditions. It counts one result per device or verified operator for a file, source history, suite and skill. Tied or negative results cannot trigger a referral. A report cannot choose a download URL, grant permission or skip a local test.

An unsafe approval suspends automatic recommendations for the same weight digest in this project, including cached copies under other names. A missing signed report pauses selection of the matching weights until the evidence arrives. An incomplete evidence scan suspends recommendations while it is incomplete. Team setup checks again before enrollment, including after downloads. Existing assignments stay in place. Review the warning and its evidence in **Resources → Project reports** before choosing a model manually.

Withdrawing a report leaves its warning visible. To resolve it, record two fresh, independent comparisons on the same inputs and have the authorized maintainer sign the resolution. Replaying older results cannot clear the warning.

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

With the node running, inspect the current settings. For each change, use the `expected` value for that scope. Each set command replaces the whole list.

```sh
kithraild licenses show
kithraild licenses set --expected "$COMPUTER_REV" --allow MIT --allow Apache-2.0
kithraild licenses show --project "$PROJECT"
kithraild licenses set --project "$PROJECT" --expected "$PROJECT_REV" --allow MIT
```

Use `--deny-all` in place of the `--allow` options to exclude all open weights. For a local tag, use the exact `reference` and `expected` from the scan. The import approval fingerprint includes more than the file digest. Run the import only if the reviewed terms permit your intended use.

```sh
kithraild ollama list --library "$LIBRARY"
kithraild ollama terms "$TAG" --library "$LIBRARY" --expected "$PIN"
kithraild ollama import "$TAG" --library "$LIBRARY" --expected "$PIN" --accept-license
kithraild ollama imported
kithraild ollama test "$MODEL_ID"
```

The optional `--quota-mib` adds a size ceiling to one import. The node also checks the owner’s free-space reserve. There is a limit of 128 imported model identities per profile. See [project enrollment](operations.md#headless-enrollment) for automatic task matching and [project focus](focus.md) to divide starts across projects.

Use the `expected` value from **model-trials show** for each change. This example permits an occasional sample and independent retests. It leaves automatic connection and report publication off.

```sh
kithraild model-trials show "$PROJECT"
kithraild model-trials set "$PROJECT" --expected "$REVISION" --publisher Qwen \
  --budget-mib 4096 --max-file-mib 1536 --keep 2 --explore --try-reports
kithraild model-trials show "$PROJECT"
kithraild model-trials terms "$RETAINED_MODEL_ID"
kithraild model-trials disable "$PROJECT" --expected "$UPDATED_REVISION"
```

Each set replaces the optional permissions. Add `--auto-connect` for project access after a successful trial. Add `--share-reports` to publish comparisons. Neither permission is implied by `--explore` or `--try-reports`.
