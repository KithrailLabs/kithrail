# What drew attention in 12 public AI projects

[Return to the 25 findings](ai-tool-friction.md)

On 20 December 2026 I took the first 15 public issues returned for each of 12 GitHub repositories, sorted by reactions in descending order. I included threads created from 1 January through 19 December 2026, covering complete days. The resulting 180 distinct threads included 133 closed and 47 open at collection. There was no filter for issue status or particular pain points.

**Compatibility between tools and APIs was the broadest category.** It appeared in 11 of the 12 repositories. The mix differed by product. Coding agent discussions included many requests for new operating systems and remote work, as well as questions about usage limits. In the two inference projects, 23 of 30 sampled threads concerned model support or performance.

## Counts by topic and product group

Each cell counts threads. The column totals differ because the groups contain different numbers of repositories. A zero means that topic was absent from the 15 selected threads per repository.

| Primary topic | Coding | Agent runtimes and SDKs | Platforms | Local inference | Total | Repositories |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| APIs, tools, skills and formats | 3 | 25 | 14 | 3 | 45 | 11 |
| Workflow and usability | 7 | 4 | 9 | 0 | 20 | 10 |
| Accounts, access and security | 8 | 2 | 8 | 0 | 18 | 6 |
| Model choice and compatibility | 2 | 0 | 3 | 12 | 17 | 5 |
| Quality and stability | 4 | 4 | 5 | 3 | 16 | 8 |
| Speed and resource use | 3 | 0 | 2 | 11 | 16 | 6 |
| State and retrieval | 0 | 8 | 6 | 0 | 14 | 4 |
| Pricing, limits and metering | 9 | 0 | 3 | 1 | 13 | 6 |
| Monitoring and evaluation | 0 | 1 | 10 | 0 | 11 | 3 |
| Device and workspace access | 9 | 1 | 0 | 0 | 10 | 4 |
| **Total** | **45** | **45** | **60** | **30** | **180** | **12** |

- **Coding agents** — Claude Code, Codex, OpenCode.
- **Agent runtimes and SDKs** — OpenClaw, LangGraph, OpenAI Agents SDK for Python.
- **Management and application platforms** — LiteLLM, Langfuse, Dify, Open WebUI.
- **Local inference tools** — Ollama, llama.cpp.

## Method and caveats

- I selected the repositories to cover coding assistants, agent frameworks, management tools, chat interfaces and local inference. These groups describe primary use cases. They do not restrict what a given tool can do.
- The GitHub Issues query for each repository was `repo:OWNER/NAME is:issue is:public created:2026-01-01..2026-12-19`, sorted by `reactions` descending, with a limit of 15. The links below preserve the returned order. Search results may change as reactions accumulate.
- Each thread received one primary topic from a reading of the title and a review of the report where clarification was needed. A cost missing from a dashboard counts under pricing. A particular model failing to load counts under model support. A named tool or message format failing across an interface counts under integration. General failures go under reliability. Other analysts may classify edge cases differently.
- Reactions also signal support for new features and interest in news. The sample reflects attention within these repositories. Multiple threads can refer to one event and a single user can file several issues. In particular, two LiteLLM entries concern the same incident. No issue status by itself establishes that a problem persists or that the report was verified.
- The topic counts and the ranking answer different questions. The sample shows what attracted reactions inside these projects. The ranking also reflects user surveys, field studies, security evidence and consequences for unattended work.

## Topic definitions

- **APIs, tools, skills and formats** — Requests for interoperability and failures at an interface, including provider-specific message formats.
- **Workflow and usability** — How users direct or interact with a task, including UI, language, documentation and steering requests.
- **Accounts, access and security** — Sign-in, subscription compatibility, access policy, privacy or reported security concerns.
- **Model choice and compatibility** — Availability of a particular model, selection behavior, model loading or a required model format.
- **Quality and stability** — Incorrect behavior, unavailability, breakage after updates and general stability work without a more specific interface problem.
- **Speed and resource use** — Latency, resource pressure, acceleration, caching and hardware backend support.
- **State and retrieval** — Saving, restoring, transferring or retrieving task state, files and knowledge.
- **Pricing, limits and metering** — Subscription costs, billing methods, allowances, resets, quotas and cost attribution.
- **Monitoring and evaluation** — Run history, analytics, traces, diagnostics, evaluations and how errors are shown.
- **Device and workspace access** — Desktop platforms, IDE integration and remote access to the user's working environment.

## Source index

The short descriptions paraphrase the topic of each thread. Follow an issue number for the full report, any maintainer response and the current status.

### Claude Code

[anthropics/claude-code](https://github.com/anthropics/claude-code)

| Issue | Opened | Status at collection | Topic | Report or request |
| --- | --- | --- | --- | --- |
| [#42796](https://github.com/anthropics/claude-code/issues/42796) | 2026-04-02 | Closed | Reliability | Decline on complex coding tasks |
| [#45596](https://github.com/anthropics/claude-code/issues/45596) | 2026-04-09 | Open | Workflow | Return of a companion feature |
| [#18435](https://github.com/anthropics/claude-code/issues/18435) | 2026-01-15 | Open | Access | Switching between accounts on desktop |
| [#17118](https://github.com/anthropics/claude-code/issues/17118) | 2026-01-09 | Closed | Access | Subscription access from a third-party client |
| [#107757](https://github.com/anthropics/claude-code/issues/107757) | 2026-11-05 | Open | Access | Information in client identification headers |
| [#36151](https://github.com/anthropics/claude-code/issues/36151) | 2026-03-19 | Closed | Access | Switching between mobile accounts |
| [#34229](https://github.com/anthropics/claude-code/issues/34229) | 2026-03-14 | Open | Access | Phone verification trouble |
| [#27302](https://github.com/anthropics/claude-code/issues/27302) | 2026-02-21 | Open | Access | Multiple accounts for one connector |
| [#16157](https://github.com/anthropics/claude-code/issues/16157) | 2026-01-03 | Open | Cost | Unexpectedly fast use of an allowance |
| [#31005](https://github.com/anthropics/claude-code/issues/31005) | 2026-03-05 | Open | Integration | Shared project instruction and skill formats |
| [#65697](https://github.com/anthropics/claude-code/issues/65697) | 2026-06-05 | Closed | Platforms | Linux desktop support |
| [#15942](https://github.com/anthropics/claude-code/issues/15942) | 2026-01-01 | Open | Platforms | Visual Studio integration |
| [#17432](https://github.com/anthropics/claude-code/issues/17432) | 2026-01-11 | Open | Cost | Regional pricing |
| [#77136](https://github.com/anthropics/claude-code/issues/77136) | 2026-07-13 | Open | Reliability | Repetitive language and style |
| [#38335](https://github.com/anthropics/claude-code/issues/38335) | 2026-03-24 | Open | Cost | Session allowance running out quickly |

### Codex

[openai/codex](https://github.com/openai/codex)

| Issue | Opened | Status at collection | Topic | Report or request |
| --- | --- | --- | --- | --- |
| [#59060](https://github.com/openai/codex/issues/59060) | 2026-11-03 | Closed | Access | Report of unintended server changes |
| [#11023](https://github.com/openai/codex/issues/11023) | 2026-02-07 | Closed | Platforms | Linux desktop support |
| [#10450](https://github.com/openai/codex/issues/10450) | 2026-02-03 | Closed | Platforms | Remote workspace support |
| [#28224](https://github.com/openai/codex/issues/28224) | 2026-06-14 | Closed | Performance | Excess disk writes from logs |
| [#8745](https://github.com/openai/codex/issues/8745) | 2026-01-05 | Open | Integration | Language server integration |
| [#9203](https://github.com/openai/codex/issues/9203) | 2026-01-14 | Open | Workflow | Undo changes to uncommitted work |
| [#28879](https://github.com/openai/codex/issues/28879) | 2026-06-18 | Closed | Cost | Unclear cost against the session limit |
| [#9224](https://github.com/openai/codex/issues/9224) | 2026-01-14 | Closed | Platforms | Controlling a session remotely |
| [#25719](https://github.com/openai/codex/issues/25719) | 2026-06-01 | Open | Performance | System processes consuming CPU and memory |
| [#30364](https://github.com/openai/codex/issues/30364) | 2026-06-27 | Closed | Reliability | Concern about reasoning quality on complex work |
| [#10410](https://github.com/openai/codex/issues/10410) | 2026-02-02 | Closed | Platforms | Support for Intel Macs |
| [#58530](https://github.com/openai/codex/issues/58530) | 2026-10-31 | Open | Cost | Shared plan limits |
| [#14593](https://github.com/openai/codex/issues/14593) | 2026-03-13 | Closed | Cost | Unexpectedly rapid token use |
| [#34035](https://github.com/openai/codex/issues/34035) | 2026-07-18 | Open | Cost | Changes to the five-hour quota |
| [#13993](https://github.com/openai/codex/issues/13993) | 2026-03-08 | Open | Platforms | Standalone installer for Windows |

### OpenCode

[anomalyco/opencode](https://github.com/anomalyco/opencode)

| Issue | Opened | Status at collection | Topic | Report or request |
| --- | --- | --- | --- | --- |
| [#7410](https://github.com/anomalyco/opencode/issues/7410) | 2026-01-09 | Closed | Access | Subscription compatibility |
| [#16992](https://github.com/anomalyco/opencode/issues/16992) | 2026-03-11 | Closed | Workflow | Side question during a main task |
| [#8501](https://github.com/anomalyco/opencode/issues/8501) | 2026-01-14 | Closed | Workflow | Inspect collapsed pasted text |
| [#27167](https://github.com/anomalyco/opencode/issues/27167) | 2026-05-12 | Closed | Workflow | Persistent goals with pause and resume |
| [#12661](https://github.com/anomalyco/opencode/issues/12661) | 2026-02-08 | Closed | Workflow | Team-based delegation |
| [#11176](https://github.com/anomalyco/opencode/issues/11176) | 2026-01-29 | Open | Platforms | VS Code extension |
| [#20695](https://github.com/anomalyco/opencode/issues/20695) | 2026-04-02 | Closed | Performance | Memory use growing over a session |
| [#7101](https://github.com/anomalyco/opencode/issues/7101) | 2026-01-06 | Closed | Workflow | Choosing instructions by project |
| [#16017](https://github.com/anomalyco/opencode/issues/16017) | 2026-03-04 | Closed | Cost | Balance and reset information via API |
| [#12954](https://github.com/anomalyco/opencode/issues/12954) | 2026-02-10 | Closed | Models | Particular model on Copilot |
| [#7602](https://github.com/anomalyco/opencode/issues/7602) | 2026-01-10 | Closed | Reliability | Failover when a model stops responding |
| [#7846](https://github.com/anomalyco/opencode/issues/7846) | 2026-01-11 | Closed | Integration | Find and invoke skills |
| [#7790](https://github.com/anomalyco/opencode/issues/7790) | 2026-01-11 | Closed | Platforms | Remote desktop connections over SSH |
| [#16219](https://github.com/anomalyco/opencode/issues/16219) | 2026-03-05 | Closed | Models | New GPT model support |
| [#23153](https://github.com/anomalyco/opencode/issues/23153) | 2026-04-17 | Closed | Cost | Additional payment method |

### OpenClaw

[openclaw/openclaw](https://github.com/openclaw/openclaw)

| Issue | Opened | Status at collection | Topic | Report or request |
| --- | --- | --- | --- | --- |
| [#75](https://github.com/openclaw/openclaw/issues/75) | 2026-01-01 | Closed | Platforms | Linux and Windows applications |
| [#5799](https://github.com/openclaw/openclaw/issues/5799) | 2026-02-01 | Closed | Reliability | Stabilization under rapid change |
| [#8650](https://github.com/openclaw/openclaw/issues/8650) | 2026-02-04 | Closed | Integration | Feishu integration choice |
| [#52808](https://github.com/openclaw/openclaw/issues/52808) | 2026-03-23 | Closed | Reliability | Missing control interface in a release |
| [#26534](https://github.com/openclaw/openclaw/issues/26534) | 2026-02-25 | Closed | Integration | DingTalk channel during setup |
| [#17019](https://github.com/openclaw/openclaw/issues/17019) | 2026-02-15 | Closed | Integration | Rejected reasoning message format |
| [#3460](https://github.com/openclaw/openclaw/issues/3460) | 2026-01-28 | Closed | Workflow | Language and localization support |
| [#2170](https://github.com/openclaw/openclaw/issues/2170) | 2026-01-26 | Closed | Integration | Feishu and WeChat support |
| [#14992](https://github.com/openclaw/openclaw/issues/14992) | 2026-02-12 | Closed | Integration | Additional web search provider |
| [#9979](https://github.com/openclaw/openclaw/issues/9979) | 2026-02-05 | Closed | Integration | Vertex AI connector |
| [#8081](https://github.com/openclaw/openclaw/issues/8081) | 2026-02-03 | Closed | Access | Per-user permissions |
| [#12602](https://github.com/openclaw/openclaw/issues/12602) | 2026-02-09 | Closed | Integration | Rich Slack messages |
| [#2317](https://github.com/openclaw/openclaw/issues/2317) | 2026-01-26 | Closed | Integration | Search provider fallback |
| [#4834](https://github.com/openclaw/openclaw/issues/4834) | 2026-01-30 | Closed | Integration | Native MCP integration |
| [#14203](https://github.com/openclaw/openclaw/issues/14203) | 2026-02-11 | Closed | Access | Concern about third-party account restrictions |

### LangGraph

[langchain-ai/langgraph](https://github.com/langchain-ai/langgraph)

| Issue | Opened | Status at collection | Topic | Report or request |
| --- | --- | --- | --- | --- |
| [#6706](https://github.com/langchain-ai/langgraph/issues/6706) | 2026-01-21 | Closed | Integration | CLI and API version mismatch |
| [#7008](https://github.com/langchain-ai/langgraph/issues/7008) | 2026-03-03 | Closed | Integration | Type checks for streaming and invocation |
| [#7692](https://github.com/langchain-ai/langgraph/issues/7692) | 2026-05-03 | Closed | State | Database drivers for checkpoints |
| [#7345](https://github.com/langchain-ai/langgraph/issues/7345) | 2026-03-30 | Closed | State | Configurable checkpoint schema |
| [#7404](https://github.com/langchain-ai/langgraph/issues/7404) | 2026-04-03 | Open | Integration | Incompatible prebuilt dependency |
| [#7420](https://github.com/langchain-ai/langgraph/issues/7420) | 2026-04-05 | Closed | Reliability | Runtime failure in cloud execution |
| [#8531](https://github.com/langchain-ai/langgraph/issues/8531) | 2026-08-05 | Closed | State | Safe removal of stale checkpoints |
| [#7793](https://github.com/langchain-ai/langgraph/issues/7793) | 2026-05-14 | Closed | Integration | Interleaving stream projections |
| [#7855](https://github.com/langchain-ai/langgraph/issues/7855) | 2026-05-19 | Closed | Workflow | Deterministic subflows for predictable tasks |
| [#6718](https://github.com/langchain-ai/langgraph/issues/6718) | 2026-01-24 | Closed | State | Saved fields lost on reload |
| [#6950](https://github.com/langchain-ai/langgraph/issues/6950) | 2026-02-26 | Open | Reliability | Unexplained cancellation during cleanup |
| [#7986](https://github.com/langchain-ai/langgraph/issues/7986) | 2026-06-02 | Closed | Integration | Validator rejects documented stream modes |
| [#8644](https://github.com/langchain-ai/langgraph/issues/8644) | 2026-08-18 | Closed | State | Keeping private state out of visible snapshots |
| [#10067](https://github.com/langchain-ai/langgraph/issues/10067) | 2026-12-07 | Open | Monitoring | Empty error message on a bad node |
| [#6823](https://github.com/langchain-ai/langgraph/issues/6823) | 2026-02-16 | Closed | Integration | Type checker incompatibility |

### OpenAI Agents SDK for Python

[openai/openai-agents-python](https://github.com/openai/openai-agents-python)

| Issue | Opened | Status at collection | Topic | Report or request |
| --- | --- | --- | --- | --- |
| [#6071](https://github.com/openai/openai-agents-python/issues/6071) | 2026-11-18 | Closed | Workflow | Documentation for durable execution |
| [#2367](https://github.com/openai/openai-agents-python/issues/2367) | 2026-01-27 | Closed | Integration | Passing metadata through tool calls |
| [#2607](https://github.com/openai/openai-agents-python/issues/2607) | 2026-03-06 | Closed | Integration | Loading skills in an agent loop |
| [#2361](https://github.com/openai/openai-agents-python/issues/2361) | 2026-01-23 | Closed | Integration | Built-in skill support |
| [#2906](https://github.com/openai/openai-agents-python/issues/2906) | 2026-04-16 | Closed | Integration | Loading instructions only when needed |
| [#2505](https://github.com/openai/openai-agents-python/issues/2505) | 2026-02-17 | Closed | Integration | Missing response identifier in streaming |
| [#4014](https://github.com/openai/openai-agents-python/issues/4014) | 2026-07-30 | Closed | Integration | SDK and protocol version support |
| [#5660](https://github.com/openai/openai-agents-python/issues/5660) | 2026-11-09 | Closed | Integration | Communication between agent systems |
| [#2269](https://github.com/openai/openai-agents-python/issues/2269) | 2026-01-07 | Closed | Workflow | Final answer after a tool stops |
| [#2384](https://github.com/openai/openai-agents-python/issues/2384) | 2026-01-30 | Closed | State | Tool calls missing from session history |
| [#2503](https://github.com/openai/openai-agents-python/issues/2503) | 2026-02-17 | Closed | State | Failure to transfer reasoning history |
| [#3181](https://github.com/openai/openai-agents-python/issues/3181) | 2026-05-07 | Closed | Integration | Skill support with Azure model APIs |
| [#3017](https://github.com/openai/openai-agents-python/issues/3017) | 2026-04-23 | Closed | State | Session storage backend |
| [#4841](https://github.com/openai/openai-agents-python/issues/4841) | 2026-09-03 | Closed | Integration | Required session header |
| [#2285](https://github.com/openai/openai-agents-python/issues/2285) | 2026-01-09 | Closed | Integration | Skill support request |

### LiteLLM

[BerriAI/litellm](https://github.com/BerriAI/litellm)

| Issue | Opened | Status at collection | Topic | Report or request |
| --- | --- | --- | --- | --- |
| [#24512](https://github.com/BerriAI/litellm/issues/24512) | 2026-03-24 | Closed | Access | Reported distribution compromise |
| [#24518](https://github.com/BerriAI/litellm/issues/24518) | 2026-03-24 | Closed | Access | Follow-up on the same distribution incident |
| [#25762](https://github.com/BerriAI/litellm/issues/25762) | 2026-04-15 | Open | Access | SSO availability on a standard plan |
| [#28772](https://github.com/BerriAI/litellm/issues/28772) | 2026-05-25 | Closed | Workflow | Simplified Chinese interface |
| [#39503](https://github.com/BerriAI/litellm/issues/39503) | 2026-09-03 | Closed | Integration | Required session header |
| [#23777](https://github.com/BerriAI/litellm/issues/23777) | 2026-03-16 | Closed | Access | Multiple provider logins |
| [#31263](https://github.com/BerriAI/litellm/issues/31263) | 2026-06-25 | Open | Performance | Gateway performance |
| [#22554](https://github.com/BerriAI/litellm/issues/22554) | 2026-03-02 | Closed | Reliability | Documentation site outage |
| [#26343](https://github.com/BerriAI/litellm/issues/26343) | 2026-04-23 | Closed | Integration | Language runtime support |
| [#24825](https://github.com/BerriAI/litellm/issues/24825) | 2026-03-31 | Closed | Reliability | Stability of existing features |
| [#29463](https://github.com/BerriAI/litellm/issues/29463) | 2026-06-02 | Closed | Models | Specific models through a provider route |
| [#20412](https://github.com/BerriAI/litellm/issues/20412) | 2026-02-04 | Closed | Cost | Missing provider cost tracking |
| [#47826](https://github.com/BerriAI/litellm/issues/47826) | 2026-10-21 | Closed | Access | Reported package integrity problem |
| [#20743](https://github.com/BerriAI/litellm/issues/20743) | 2026-02-09 | Closed | Integration | Reasoning format mismatch across providers |
| [#24037](https://github.com/BerriAI/litellm/issues/24037) | 2026-03-18 | Closed | Reliability | Missing bundled chat page |

### Langfuse

[langfuse/langfuse](https://github.com/langfuse/langfuse)

| Issue | Opened | Status at collection | Topic | Report or request |
| --- | --- | --- | --- | --- |
| [#12738](https://github.com/langfuse/langfuse/issues/12738) | 2026-03-23 | Open | Access | Single sign-on for the MCP server |
| [#11874](https://github.com/langfuse/langfuse/issues/11874) | 2026-02-04 | Open | Monitoring | Trace filtering behavior |
| [#12614](https://github.com/langfuse/langfuse/issues/12614) | 2026-03-16 | Open | Monitoring | Breaking dashboards down by organization |
| [#16077](https://github.com/langfuse/langfuse/issues/16077) | 2026-08-13 | Open | Cost | Parent row omits nested model costs |
| [#11607](https://github.com/langfuse/langfuse/issues/11607) | 2026-01-19 | Open | Monitoring | Missing instructions in a generation trace |
| [#12337](https://github.com/langfuse/langfuse/issues/12337) | 2026-03-02 | Open | Monitoring | Linking spans across traces |
| [#14145](https://github.com/langfuse/langfuse/issues/14145) | 2026-06-10 | Open | Access | Restricting account creation to invitees |
| [#18210](https://github.com/langfuse/langfuse/issues/18210) | 2026-10-05 | Open | Cost | Usage total excludes some users |
| [#11997](https://github.com/langfuse/langfuse/issues/11997) | 2026-02-12 | Closed | Workflow | Branches for prompt development |
| [#19177](https://github.com/langfuse/langfuse/issues/19177) | 2026-10-22 | Closed | Access | Dependency patch level in distributed images |
| [#18133](https://github.com/langfuse/langfuse/issues/18133) | 2026-10-01 | Closed | Monitoring | Control of what reviewers see |
| [#11941](https://github.com/langfuse/langfuse/issues/11941) | 2026-02-09 | Open | Monitoring | Misleading graph of agent interactions |
| [#11611](https://github.com/langfuse/langfuse/issues/11611) | 2026-01-19 | Closed | Monitoring | Trouble navigating a trace |
| [#12867](https://github.com/langfuse/langfuse/issues/12867) | 2026-03-27 | Closed | Monitoring | A handled tool failure appears successful |
| [#13872](https://github.com/langfuse/langfuse/issues/13872) | 2026-05-27 | Closed | Monitoring | Evaluation scores fail to load |

### Dify

[langgenius/dify](https://github.com/langgenius/dify)

| Issue | Opened | Status at collection | Topic | Report or request |
| --- | --- | --- | --- | --- |
| [#35689](https://github.com/langgenius/dify/issues/35689) | 2026-04-29 | Closed | Integration | Support for creating and using skills |
| [#34741](https://github.com/langgenius/dify/issues/34741) | 2026-04-08 | Closed | Reliability | Release blockers |
| [#36395](https://github.com/langgenius/dify/issues/36395) | 2026-05-19 | Open | Workflow | Editing a user message and rerunning |
| [#35658](https://github.com/langgenius/dify/issues/35658) | 2026-04-28 | Closed | Integration | Interactive MCP outputs |
| [#32555](https://github.com/langgenius/dify/issues/32555) | 2026-02-25 | Closed | Workflow | Pausing a loop for human input |
| [#32453](https://github.com/langgenius/dify/issues/32453) | 2026-02-21 | Closed | Workflow | Human input during a loop |
| [#32266](https://github.com/langgenius/dify/issues/32266) | 2026-02-12 | Closed | Integration | Agent plugin validation failure |
| [#39694](https://github.com/langgenius/dify/issues/39694) | 2026-07-28 | Closed | State | Synchronization after an upgrade |
| [#35565](https://github.com/langgenius/dify/issues/35565) | 2026-04-25 | Closed | Reliability | Missing models after browser cache change |
| [#33598](https://github.com/langgenius/dify/issues/33598) | 2026-03-17 | Closed | Integration | Prompt message type error |
| [#32310](https://github.com/langgenius/dify/issues/32310) | 2026-02-13 | Closed | Workflow | Managing workflows as versioned code |
| [#32048](https://github.com/langgenius/dify/issues/32048) | 2026-02-06 | Closed | Integration | Plugin not found |
| [#32391](https://github.com/langgenius/dify/issues/32391) | 2026-02-18 | Closed | Integration | Unexpected streaming instead of blocking |
| [#32372](https://github.com/langgenius/dify/issues/32372) | 2026-02-17 | Closed | State | Retrieval configuration failure |
| [#35707](https://github.com/langgenius/dify/issues/35707) | 2026-04-29 | Closed | State | Missing source attribution after deduplication |

### Open WebUI

[open-webui/open-webui](https://github.com/open-webui/open-webui)

| Issue | Opened | Status at collection | Topic | Report or request |
| --- | --- | --- | --- | --- |
| [#23990](https://github.com/open-webui/open-webui/issues/23990) | 2026-04-22 | Closed | Workflow | Losing reading position in a chat |
| [#21564](https://github.com/open-webui/open-webui/issues/21564) | 2026-02-18 | Closed | Workflow | Editing and continuing a response |
| [#21675](https://github.com/open-webui/open-webui/issues/21675) | 2026-02-20 | Open | Monitoring | Usage analytics |
| [#35072](https://github.com/open-webui/open-webui/issues/35072) | 2026-11-25 | Closed | Workflow | Recent chats on the start screen |
| [#20629](https://github.com/open-webui/open-webui/issues/20629) | 2026-01-12 | Closed | Integration | MCP response errors |
| [#23357](https://github.com/open-webui/open-webui/issues/23357) | 2026-04-02 | Open | Models | Model access to original media |
| [#27598](https://github.com/open-webui/open-webui/issues/27598) | 2026-07-27 | Closed | Models | Choosing a different model for delegated work |
| [#24553](https://github.com/open-webui/open-webui/issues/24553) | 2026-05-10 | Closed | Integration | Chat endpoint error |
| [#25585](https://github.com/open-webui/open-webui/issues/25585) | 2026-06-02 | Closed | State | Missing web search context after update |
| [#23339](https://github.com/open-webui/open-webui/issues/23339) | 2026-04-02 | Closed | State | Reinjecting prior reasoning into context |
| [#21341](https://github.com/open-webui/open-webui/issues/21341) | 2026-02-12 | Closed | Integration | Skill support |
| [#22528](https://github.com/open-webui/open-webui/issues/22528) | 2026-03-10 | Closed | State | Transferring attachments to a terminal |
| [#20639](https://github.com/open-webui/open-webui/issues/20639) | 2026-01-13 | Open | Integration | Image endpoint compatibility |
| [#21348](https://github.com/open-webui/open-webui/issues/21348) | 2026-02-13 | Closed | Performance | Unresponsive browser with long reasoning traces |
| [#26700](https://github.com/open-webui/open-webui/issues/26700) | 2026-07-02 | Open | Integration | Responses API support |

### Ollama

[ollama/ollama](https://github.com/ollama/ollama)

| Issue | Opened | Status at collection | Topic | Report or request |
| --- | --- | --- | --- | --- |
| [#15051](https://github.com/ollama/ollama/issues/15051) | 2026-03-25 | Closed | Performance | Memory-efficient inference |
| [#15832](https://github.com/ollama/ollama/issues/15832) | 2026-04-27 | Open | Reliability | Intermittent model server errors |
| [#14493](https://github.com/ollama/ollama/issues/14493) | 2026-02-27 | Open | Integration | Tool calls and sampling options |
| [#17778](https://github.com/ollama/ollama/issues/17778) | 2026-08-15 | Open | Integration | Chat message validation failure |
| [#15393](https://github.com/ollama/ollama/issues/15393) | 2026-04-07 | Open | Performance | Additional accelerator support |
| [#15663](https://github.com/ollama/ollama/issues/15663) | 2026-04-18 | Closed | Cost | Quota details through the API |
| [#15626](https://github.com/ollama/ollama/issues/15626) | 2026-04-16 | Closed | Performance | Controlling image token use |
| [#15419](https://github.com/ollama/ollama/issues/15419) | 2026-04-08 | Open | Reliability | Frequent cloud service errors |
| [#16417](https://github.com/ollama/ollama/issues/16417) | 2026-06-02 | Closed | Models | Model loading stopped after an update |
| [#18360](https://github.com/ollama/ollama/issues/18360) | 2026-09-10 | Closed | Models | New model in the cloud catalog |
| [#14575](https://github.com/ollama/ollama/issues/14575) | 2026-03-03 | Closed | Models | Imported model files fail to load |
| [#16714](https://github.com/ollama/ollama/issues/16714) | 2026-06-14 | Closed | Performance | Prompt caching |
| [#15453](https://github.com/ollama/ollama/issues/15453) | 2026-04-09 | Open | Reliability | Repeated failures across hosted models |
| [#15189](https://github.com/ollama/ollama/issues/15189) | 2026-04-01 | Open | Performance | Memory use of cached context |
| [#16664](https://github.com/ollama/ollama/issues/16664) | 2026-06-10 | Open | Models | Support for a new model architecture |

### llama.cpp

[ggml-org/llama.cpp](https://github.com/ggml-org/llama.cpp)

| Issue | Opened | Status at collection | Topic | Report or request |
| --- | --- | --- | --- | --- |
| [#20977](https://github.com/ggml-org/llama.cpp/issues/20977) | 2026-03-25 | Closed | Performance | Cache compression support |
| [#22319](https://github.com/ggml-org/llama.cpp/issues/22319) | 2026-04-24 | Closed | Models | New DeepSeek model family |
| [#21978](https://github.com/ggml-org/llama.cpp/issues/21978) | 2026-04-16 | Closed | Performance | Faster generation using a draft model |
| [#22776](https://github.com/ggml-org/llama.cpp/issues/22776) | 2026-05-06 | Closed | Models | Additional model architecture |
| [#20039](https://github.com/ggml-org/llama.cpp/issues/20039) | 2026-03-02 | Closed | Performance | Decoding speed for Qwen models |
| [#29058](https://github.com/ggml-org/llama.cpp/issues/29058) | 2026-09-18 | Open | Models | Support for additional weight formats |
| [#20697](https://github.com/ggml-org/llama.cpp/issues/20697) | 2026-03-17 | Closed | Performance | Disk storage for cached context |
| [#19138](https://github.com/ggml-org/llama.cpp/issues/19138) | 2026-01-27 | Closed | Integration | Compatible Responses API |
| [#26369](https://github.com/ggml-org/llama.cpp/issues/26369) | 2026-07-31 | Closed | Models | DeepSeek model support |
| [#19335](https://github.com/ggml-org/llama.cpp/issues/19335) | 2026-02-04 | Closed | Models | Optical character recognition model |
| [#26590](https://github.com/ggml-org/llama.cpp/issues/26590) | 2026-08-04 | Closed | Models | New model family support |
| [#21725](https://github.com/ggml-org/llama.cpp/issues/21725) | 2026-04-10 | Open | Performance | Hardware accelerator backend |
| [#25096](https://github.com/ggml-org/llama.cpp/issues/25096) | 2026-06-28 | Closed | Performance | Faster decoding and verification |
| [#20914](https://github.com/ggml-org/llama.cpp/issues/20914) | 2026-03-23 | Closed | Models | Real-time audio model support |
| [#18931](https://github.com/ggml-org/llama.cpp/issues/18931) | 2026-01-19 | Closed | Models | Mixture-of-experts architecture support |
