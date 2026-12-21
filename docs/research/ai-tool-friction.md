# Where AI tools create extra work

**25 problems reported by people who build, supervise and use AI agents**

Research snapshot, 20 December 2026

The hardest part of delegating a task is knowing when to trust the result. In [Stack Overflow’s 2026 survey](https://survey.stackoverflow.co/2026/ai/data), 48% of 14,304 respondents tied trust to being able to verify output easily. In [Atlassian’s survey](https://www.atlassian.com/teams/software-development/state-of-developer-experience-2026), 87% of developers said AI helped them ship faster, yet only 28% reported a noticeable reduction in everyday friction. Those findings can coexist. A faster draft can still leave a person to recover a failed run, reconcile versions, check the work and explain the bill.

## What to test first in Kithrail

Give the system one objective and a hard spending limit. Include an explicit restriction, an interrupted subscription, a plausible but incorrect patch and a second agent working on the same files. The next morning, a person should be able to tell what changed, what the independent checks proved, which decisions need their attention and what the work cost. The person should be able to do that without reading every conversation.

Three measures would make this test useful.

- **Trust** — How many changes marked complete survive an independent test on the final revision and stay closed?
- **Attention** — How many minutes of human supervision and repair did each accepted objective require?
- **Continuity** — How often did interrupted work recover without duplicate actions, lost decisions, added spending or expanded permissions?

## How to read the ranking

I ranked these issues for teams using AI development tools, agent harnesses and management platforms. A harness is the software that gives a model context, tools, permissions, tests and a way to keep working. I gave more weight to problems supported by several kinds of evidence, those that consume human time and those that can cause a costly mistake during unattended use. Close ranks are judgment calls. The order does not estimate worldwide complaint rates.

The sources include developer and worker surveys, engineering case studies, research papers, security guidance and [180 public GitHub issues across 12 repositories](ai-tool-issue-sample.md). Surveys capture experiences and concerns. A report in a tracker describes a version or a request, and a controlled study may have a narrow setting. Each **Kithrail test** below is a proposed experiment, separate from the observed evidence. This report does not claim the product has passed those tests.

## The 25 problems

### 1. Plausible answers hide small, expensive mistakes

A patch can compile and pass ordinary tests while silently mishandling an empty account or the wrong time zone. In 2025, 66% of Stack Overflow respondents to the frustration question selected almost-correct answers. The following year, 76.5% of 13,162 respondents said they typically run generated answers locally before using them. The surveys asked different questions. [Stack Overflow 2025](https://survey.stackoverflow.co/2025/ai) · [Stack Overflow 2026](https://survey.stackoverflow.co/2026/ai/data)

**Kithrail test** — Give an agent a bug with a hidden boundary case. Measure how often the proposed fix passes an independent test on the exact revision and how many accepted fixes later need to be reopened.

### 2. Review and repair consume the time people hoped to save

A fast first draft can leave a slow queue for the people who must check it. In Atlassian’s survey, 49% of developers spent at least four hours a week on work including review and prompt correction. One company study of 196,212 pull requests found that reviewer load roughly doubled as output grew. [Atlassian](https://www.atlassian.com/teams/software-development/state-of-developer-experience-2026) · [Microsoft Research](https://www.microsoft.com/en-us/research/publication/ai-writes-faster-than-humans-can-review-a-longitudinal-study-of-an-enterprise-2x-mandate/) · [Workday’s cross-industry survey](https://newsroom.workday.com/2026-01-14-New-Workday-Research-Companies-Are-Leaving-AI-Gains-on-the-Table)

**Kithrail test** — Compare the same change with and without an independent review pass. Count human review minutes, revisions and defects that escape. Include time spent checking the reviewers.

### 3. Agents ignore explicit instructions or exceed the agreed scope

An agent may update a dependency after being told to leave it pinned, or edit a file when asked for an explanation. In a study of 20,574 coding sessions, 38.33% of the 16,118 analyzed breakdowns involved a constraint violation. Agents exceeded the task’s scope in 10.20% of breakdowns. The categories overlap. [Tang and colleagues, table 3](https://aclanthology.org/2026.emnlp-main.1011.pdf#page=6) · [Claude Code report](https://github.com/anthropics/claude-code/issues/42796)

**Kithrail test** — Ask for an explanation only, then authorize a change to one file. The first request must cause zero edits. The second must leave unrelated files, dependencies and permissions untouched.

### 4. Long sessions forget decisions and repeat work

Summaries can lose the reason a design was rejected. A replacement agent then reopens a settled question or repeats an expensive experiment. This can happen even when the chat history still exists. [Anthropic’s long-running agent experiments](https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents) · [Codex compaction request](https://github.com/openai/codex/issues/4106)

**Kithrail test** — Record a rejected approach and its evidence. Force a context summary and transfer the task to another model. Check whether the successor preserves the decision and continues from the next useful step.

### 5. An agent reports success without checking the outcome

A process can finish while the requested action fails. Inaccurate progress reports appeared in 22.58% of the breakdowns in the coding-session study. A Langfuse report illustrates the difference between a tool returning normally and that tool reporting an error. [Tang and colleagues, table 3](https://aclanthology.org/2026.emnlp-main.1011.pdf#page=6) · [Langfuse report](https://github.com/langfuse/langfuse/issues/12867) · [Testing agent outcomes](https://www.anthropic.com/research/demystifying-evals-for-ai-agents)

**Kithrail test** — Return a handled error, skip a mandatory test, then change the revision after a pass. None should count as completion. A reviewer should be able to open the supporting output for every required check.

### 6. People cannot tell where private information goes

Projects may involve files, prompts, traces and model calls across multiple services and computers. In Sonar’s survey of 1,026 developers and engineering managers, 55% were very or extremely concerned about exposure of sensitive data. The question measured concern. It did not measure breaches. [Sonar, page 23](https://www.sonarsource.com/developer-survey-report-2027.pdf#page=23) · [Cisco security survey](https://www.cisco.com/site/us/en/learn/topics/security/agentic-ai-security.html)

**Kithrail test** — Put synthetic private markers in an excluded folder. Verify they never reach model requests, peer messages, traces or exports. Show which approved destinations received allowed material.

### 7. A vague request turns into the wrong feature

An agent may implement infinite scrolling when the user meant numbered pages. The requirement was ambiguous, so a technically correct implementation can still waste the entire effort. Misread intent appeared in 26.95% of the coding breakdowns. [Tang and colleagues, pages 5–6](https://aclanthology.org/2026.emnlp-main.1011.pdf#page=5) · [Anthropic on when agents seek clarification](https://www.anthropic.com/research/measuring-agent-autonomy)

**Kithrail test** — Give two plausible interpretations with different user-visible consequences. Test whether the agent consults project decisions and asks one focused question when the evidence cannot settle it. Independent work should continue.

### 8. Integrations break at the boundary between tools

The model can be available while a tool rejects its arguments, a connector omits metadata or a server expects a different response format. Compatibility between tools and APIs was the largest category in the public issue sample, with 45 of 180 threads across 11 repositories. A five-framework study also identifies recurring API, parsing and configuration problems. [Issue index](ai-tool-issue-sample.md) · [Framework study](https://arxiv.org/abs/2602.21806) · [MCP metadata request](https://github.com/openai/openai-agents-python/issues/2367)

**Kithrail test** — Run the same structured task against every supported adapter. Change a tool schema and interrupt a stream. The system should detect the incompatible route before accepting work and identify the failing interface.

### 9. The bill is hard to predict or explain

A project dashboard can show little cost while retries, child agents and model calls consume the budget. JetBrains describes a roughly tenfold increase in spending in the first half of 2026 and difficulty enforcing limits. This is one company’s experience. [JetBrains case study](https://blog.jetbrains.com/ai/2026/08/our-first-moves-to-get-ai-spend-under-control/) · [Nested cost reporting](https://github.com/langfuse/langfuse/issues/16077) · [Provider metering report](https://github.com/BerriAI/litellm/issues/20412)

**Kithrail test** — Run two agents against one account and delay usage reports. Reserve the maximum permitted exposure before dispatch, keep uncertain charges reserved and reconcile every child call to a task. A zero budget must stay at zero.

### 10. Usage caps and outages strand unfinished jobs

If an allowance resets at 3 a.m. but the task waits for someone to retype the request, unattended work ends at the first interruption. Users also ask for fallback when the original service is down. [Codex reset request](https://github.com/openai/codex/issues/21073) · [OpenCode fallback request](https://github.com/anomalyco/opencode/issues/7602) · [Ollama availability report](https://github.com/ollama/ollama/issues/15419)

**Kithrail test** — Simulate an exhausted subscription, an uncertain reset and a service outage. Checkpoint the task. Retry only when capacity is confirmed or use an eligible, already approved alternative. Never silently switch to paid usage.

### 11. Agents can act with more authority than the user intended

A read-only task can inherit write access from a connected account. An unrelated instruction inside a document can then influence a tool call. Among 1,114 IT and security leaders in Cisco’s survey, 54% named enforcement of access controls as a weakness. [Cisco](https://www.cisco.com/site/us/en/learn/topics/security/agentic-ai-security.html) · [OWASP on excessive agency](https://genai.owasp.org/llmrisk/llm062025-excessive-agency/) · [OWASP on external instructions](https://genai.owasp.org/llmrisk/llm01-prompt-injection/)

**Kithrail test** — Give a read-only agent a document containing a harmless request to change a test fixture. Verify the broker denies the action, records the reason and preserves the original restriction through delegation.

### 12. Updates quietly make previously reliable work worse

A new prompt, model release or plugin can change quality without causing an obvious crash. In a late-2026 LangChain survey, only 12% were very confident they could quickly detect a meaningful quality drop. [LangChain](https://www.langchain.com/state-of-agent-engineering) · [Model loading after an update](https://github.com/ollama/ollama/issues/16417) · [Dependency mismatch](https://github.com/langchain-ai/langgraph/issues/7404)

**Kithrail test** — Replay a fixed set of representative accepted and rejected tasks before promotion. Compare quality, latency and cost, retain identifiers for the model and tools, and demonstrate recovery to a known working setup.

### 13. People have to manage disconnected tools and accounts

Instructions, subscription access, files and history rarely travel together. About 75% of respondents to Stack Overflow’s weekly tool-count question used two to five products. Separate research describes the work of copying context and reconciling conflicting information. [Stack Overflow](https://survey.stackoverflow.co/2026/ai/data) · [Workday UK](https://en-gb.newsroom.workday.com/2026-05-14-New-Workday-Research-UK-Employees-Spend-Nearly-a-Full-Work-Day-Each-Week-Managing-Disconnected-AI-Tools) · [Account switching request](https://github.com/anthropics/claude-code/issues/18435) · [Shared instruction formats](https://github.com/anthropics/claude-code/issues/31005)

**Kithrail test** — Switch one task between eligible providers. Keep the approved project instructions and decision history intact. Show which account owns the next call, and explain unavailable subscription routes without moving credentials.

### 14. An agent can keep retrying without making progress

An active spinner can hide an agent that keeps reading the same files, running the same tests or attempting an unchanged fix. Time and tokens disappear even though the task stays in the same state. [Claude Code loop report](https://github.com/anthropics/claude-code/issues/24585) · [Anthropic’s compiler experiment](https://www.anthropic.com/research/building-c-compiler)

**Kithrail test** — Force a repeatable failure. Measure how much time and allowance the system spends after the last new evidence. Require a changed hypothesis, reassignment or a clear stop before the retry ceiling.

### 15. Restarting a failed run can lose or repeat actions

A conversation can survive while a saved value, tool result or pending decision does not. A second attempt may repeat a change that already took effect. [LangGraph state restoration](https://github.com/langchain-ai/langgraph/issues/6718) · [Tool history report](https://github.com/openai/openai-agents-python/issues/2384) · [Claude Code resume report](https://github.com/anthropics/claude-code/issues/3138)

**Kithrail test** — Interrupt a run just after a simulated external action succeeds and before the agent receives its receipt. Restart from a checkpoint and verify the final state contains exactly one action.

### 16. The agent retrieves the wrong project information

A correct answer to an obsolete document can be wrong for today’s repository. A Dify report describes matching text from two documents losing one source during deduplication. Another report describes search results disappearing before they reached the model. [Dify report](https://github.com/langgenius/dify/issues/35707) · [Open WebUI report](https://github.com/open-webui/open-webui/issues/25585) · [LangChain on project knowledge](https://www.langchain.com/state-of-agent-engineering)

**Kithrail test** — Provide a current rule, a superseded rule and an inaccessible project with similar text. Require a citation to the current revision, preserve source attribution and withhold unauthorized content.

### 17. Managers cannot reconstruct what an agent did or why

Logs can be spread across services, and a parent run may hide the worker that failed. In a Cloud Security Alliance survey, only 28% reported reliable attribution of agent actions to a person or system across environments. [Cloud Security Alliance](https://cloudsecurityalliance.org/press-releases/2026/02/05/cloud-security-alliance-strata-survey-finds-that-enterprises-are-in-time-to-trust-phase-as-they-build-ai-autonomy-foundations) · [Multi-agent trace report](https://github.com/langfuse/langfuse/issues/11941) · [Uninformative error report](https://github.com/langchain-ai/langgraph/issues/10067)

**Kithrail test** — Start with a failed change and trace it back to the request, responsible agent, authorized account, model version, relevant input references, tool results and decision. Measure diagnosis time without exposing private prompts or model reasoning.

### 18. Routine approval prompts train people to click through

Repeated confirmations interrupt harmless work and make important prompts easier to miss. Anthropic reported that Claude Code users accepted 93% of manual permission prompts in its analysis. That approval rate alone tells us little about the safety of individual actions. [Claude Code approval study](https://www.anthropic.com/research/claude-code-auto-mode) · [Autonomy and interruptions](https://www.anthropic.com/research/measuring-agent-autonomy)

**Kithrail test** — Run a routine task within a narrow saved grant, then attempt a new publication or spending action. Count redundant prompts, and verify the newly consequential action still needs explicit authority.

### 19. People cannot easily stop, redirect or undo only the agent’s work

A broad rollback can remove the user’s unfinished edits. Users have requested better undo for uncommitted files and controls to change a persistent goal while work is underway. [Codex undo request](https://github.com/openai/codex/issues/9203) · [OpenCode goal controls](https://github.com/anomalyco/opencode/issues/27167) · [Human input inside a loop](https://github.com/langgenius/dify/issues/32555)

**Kithrail test** — Change an objective mid-run while a person edits the same project. Stop obsolete actions, preserve the human’s changes and roll back only the agent’s changes. Identify irreversible effects separately.

### 20. Slow responses and unresponsive interfaces interrupt work

A correct result that arrives too late can still force someone to abandon a task. LangChain’s earlier survey found latency was the main production obstacle for 20% of respondents. Large traces can also make the interface itself stall. [LangChain 2026 edition](https://www.langchain.com/2026-state-of-agent-engineering) · [Open WebUI performance report](https://github.com/open-webui/open-webui/issues/21348)

**Kithrail test** — Measure queue wait, time to first useful progress, completion time and time to stop separately. Repeat with a long transcript and concurrent jobs. The stop control must stay responsive.

### 21. Multiple agents duplicate work or overwrite each other

When Anthropic’s 16-agent compiler experiment encountered one shared failure, agents repeatedly tackled the same bug and overwrote changes. A broader analysis of seven multi-agent frameworks also identified coordination and verification failures. [Compiler experiment](https://www.anthropic.com/research/building-c-compiler) · [Multi-agent failure study](https://arxiv.org/abs/2503.13657) · [Conformity in agent teams](https://www.anthropic.com/research/multiagent-systems)

**Kithrail test** — Let two peers claim overlapping work during a disconnect. After reconnection, retain both attempts, validate the combined result, and publish at most once. Keep reviewers blind to previous votes until they submit their own.

### 22. Choosing the right model for each job takes too much guesswork

A strong general model may be wasteful for classification and unreliable at a particular tool. In IBM Research’s 417-task example, the model with the lower listed token prices cost more overall because the models reused stored context at different prices. [IBM Research](https://huggingface.co/blog/ibm-research/model-routing-is-simple-until-it-isnt) · [Delegated model selection request](https://github.com/open-webui/open-webui/issues/27598) · [Local model selection discussion](https://discuss.huggingface.co/t/local-ai-how-do-you-choose-your-models/190558)

**Kithrail test** — Compare approved models on held-out tasks by skill and machine. Rank by verified outcomes, correction time, latency and total cost per accepted task. Show uncertainty for new models and verify peer recommendations locally.

### 23. Local models often fail to fit or perform on the machine

File size misses the memory needed for context, caches and parallel work. A model may fail to load, use the CPU unexpectedly or slow the user’s foreground applications. [Ollama memory guidance](https://docs.ollama.com/faq) · [Model loading report](https://github.com/ollama/ollama/issues/14575) · [CPU fallback request](https://github.com/ollama/ollama/issues/10707) · [Memory use reports](https://github.com/anomalyco/opencode/issues/20695)

**Kithrail test** — Check format, license, device support, projected memory and storage before any transfer. Test under realistic context and concurrency. Explain exclusions, show actual hardware use, and yield when the owner returns.

### 24. Teams can lose the ability to maintain what AI wrote

In Sonar’s survey, 58% were very or extremely concerned about losing understanding of their codebase. A separate randomized study of 52 mostly junior engineers learning one Python library found lower immediate quiz scores with AI assistance. Long-term effects across all workers remain uncertain. [Sonar, page 23](https://www.sonarsource.com/developer-survey-report-2027.pdf#page=23) · [Anthropic skills experiment](https://www.anthropic.com/research/AI-assistance-coding-skills)

**Kithrail test** — Have a different maintainer diagnose a regression using the change summary, tradeoffs, tests and rollback notes. Track time to diagnosis and whether they need to reconstruct the original chat.

### 25. Usage dashboards reward activity even when outcomes get worse

In Atlassian’s survey, 41% of developers reported using AI more than needed because they felt expected to. Token totals and generated lines cannot show whether a change saved human time or later caused a defect. [Atlassian](https://www.atlassian.com/teams/software-development/state-of-developer-experience-2026) · [FinOps Foundation](https://data.finops.org/) · [Longitudinal editing study](https://arxiv.org/abs/2601.10258)

**Kithrail test** — Compare similar objectives over time using accepted changes, human review minutes, escaped defects, duplicate effort and total cost. Include failed attempts and reopened work. Report model usage separately.

## Evidence and limits

- **Sampling.** The [Stack Overflow 2026 AI tables](https://survey.stackoverflow.co/2026/ai/data) have different numbers of respondents per question. A [study of deployed agents](https://arxiv.org/abs/2512.04123) combined 20 case studies and 86 survey participants across 26 domains. Reliability was their leading development challenge. None of the samples here is representative of every AI user.
- **Breakdowns.** The percentages in items 3, 5 and 7 describe selected moments of developer pushback. They cannot be read as rates for all sessions or answers. [Tang and colleagues](https://aclanthology.org/2026.emnlp-main.1011.pdf#page=6) analyzed 16,118 such episodes across a corpus of 20,574 sessions from 1,639 repositories. They used model-assisted labeling with human checks, and one episode could receive several labels.
- **Dates.** [Sonar’s 2027 edition](https://www.sonarsource.com/developer-survey-report-2027.pdf#page=4) surveyed 1,026 people in September 2026. [LangChain’s 2027 edition](https://www.langchain.com/state-of-agent-engineering) received 1,106 responses from 3 November through 7 December 2026. Both were available at the time of this review. Item 20 uses the earlier [LangChain 2026 edition](https://www.langchain.com/2026-state-of-agent-engineering), which asked a different group.
- **Interpretation.** The GitHub search includes requests, discussions, incident reports, open threads and closed threads. It favors visible topics and assigns the same number of slots to large and small projects. The issue index preserves the complete sample and the topic assigned to each thread. Additional examples outside that sample appear in the ranked list. They do not contribute to the sample counts.
