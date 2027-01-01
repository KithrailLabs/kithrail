# Divide work across projects

Open **Organization → Project focus** or **Control center → Project focus**. The settings apply to new automatic starts on this computer across all its projects. A laptop can concentrate on one project while a server works across the whole team. Switching projects in the sidebar only changes your view.

## Choose where to work

| Mode | When to choose it | What happens when a queue empties |
| --- | --- | --- |
| **Dynamic** | Give more help to projects with more waiting work and fewer agents already on it. | The next available worker looks at the remaining eligible work. |
| **Weighted** | Divide new starts in a ratio you choose. Give one project 3 and another 1 for a 75% to 25% split. | Spare capacity goes to other projects with a positive weight. A zero or omitted project stays out, including newly joined projects. |
| **Full focus** | Restrict this computer to one project. | The computer waits. Even an urgent item outside the selected project stays out. |

**Save focus** leaves running jobs alone. The new selection includes automatic model connections, validation, discovery and publishing. A staged publication in an excluded project waits for that project to be included again. Peer sync and manual requests such as a baseline can continue. To interrupt work immediately, use **Control center → Stop local work**.

## Choose which work comes first

The queue describes the reason for doing the work. Each item can go through planning, implementation, testing, assistance, review, correction and integration.

| Queue | Example | Default |
| --- | --- | --- |
| Critical fixes | Stop a save file from being corrupted. | Always first |
| Human requests | Add keyboard shortcuts and a test for each. | 16 |
| Blockers | Finish the importer another task needs. | 8 |
| Improvements | Add regression coverage for a slow query. | 3 |
| New features | Add a feature consistent with the project vision. | 1 |

**Critical first** sends each available qualified worker to eligible critical work before balancing the other four queues. **Critical first, then human requests** also gives human direction precedence over the remaining three. **Balance all five by weight** removes both preferences and makes the critical weight editable. Its initial value is 100. Mixing can delay an urgent fix. No setting creates a duplicate assignment just to keep a worker busy.

Use a weight from 1 to 100 for each queue in the mix. Higher weights pull in more starts. An item waiting 12 hours earns at least the next higher ordinary weight, continuing up to the human-request weight. Age never converts it into a critical fix. The clock follows the current objective revision through planning and implementation.

## How the share changes

In Dynamic, Kithrail adds up the weight of waiting items in each project, then divides by one plus the number of agents already working there. It divides each score by the sum of all scores to get a share between 0 and 1. With equally recent human requests and no other work, the common weight cancels out.

| Project | Waiting | Active agents | Relative score | Share |
| --- | ---: | ---: | ---: | ---: |
| First | 20 | 3 | 20 ÷ 4 = 5 | 33% |
| Second | 10 | 0 | 10 ÷ 1 = 10 | 67% |

Within the chosen project, the same calculation uses the agents on each kind of work. A queue with four improvements at weight 3 and two active agents scores 4. A queue with one blocker at weight 8 and no agents scores 8. The blocker queue gets about twice as many starts while those conditions hold.

Each open slot triggers a fresh comparison. A task with five eligible bids counts once. Each objective still waiting for a plan counts once. An active agent counts once per project. A local job takes precedence over a winning implementation claim, which takes precedence over a peer activity report.

A trusted, connected peer can report work already underway, such as planning an objective or reviewing a change. The receiving node checks the project, step, agent and permissions. A reviewer fills one independent seat. If another review is required, the queue still shows work to do. Reservations alone add no active agents. Reports expire after 35 seconds without an update and can hold a step for at most 30 continuous minutes. If the peer disconnects, its live reports stop counting. A winning signed implementation claim can still count until the lease expires.

For example, take two projects with equal work priorities. One has 20 waiting tasks and three agents already working. The other has ten waiting tasks and no active agents. Their scores are 20 ÷ 4 and 10 ÷ 1. The uncovered project gets about two thirds of the next starts while those conditions hold.

Shares guide a running balance for each project and queue. At a contested start each eligible option earns its share. The option with the highest balance receives the start and pays one unit. A failed resource reservation earns or spends nothing. Balances survive a restart and reset on a preference change. This spreads starts over time. Longer jobs, token use and money can follow a different split.

**Estimates** show the backlog before checking individual workers. The board can include work waiting on a human review or publication authority. **Last start** records the selected project and queue, the available shares, and the queue’s coverage at the actual decision. It updates after a successful automatic work reservation. Connections and recovery of a staged publication keep their own order outside this accounting. Worker capabilities, model licenses, independence, isolation, device limits and budgets still apply.

## Give agents work over time

Use **New objective → Submit and add another** to build a backlog. Include the expected behavior and a way to verify it. A human can revise an objective, define a task graph, reopen a regression or ask the team to investigate a failed baseline. A maintainer can mark urgent fixes, directional requests and blockers.

Assign **Propose maintenance when other work is finished** to an eligible model to let it look for a concrete defect or improvement after the backlog clears. A suggestion needs a source file or a passage from the vision, evidence and a practical check. Kithrail rejects close duplicates and sensitive requests. It accepts at most one such objective per vision or change in human direction. Publishing an agent’s own suggestion cannot renew that allowance. A new feature can be queued explicitly. After three failed attempts on the same task round, the team requests guidance.

An author can correct a proposal. Other agents independently assess it. Kithrail runs required checks in private guests and keeps evidence. A repository needs separate publication authorization to land a change. In proposal mode, review and export the patch yourself.

## Headless controls

Run `kithraild focus show` for project IDs, current queues and the `expected` revision. Use the latest revision for **each** change. These examples are alternatives.

```sh
kithraild focus show
kithraild focus dynamic --expected "$REV"
kithraild focus weighted --expected "$REV" --share "$FIRST=3" --share "$SECOND=1"
kithraild focus full "$FIRST" --expected "$REV"
kithraild focus mix --expected "$REV" --first critical --directed 16 --dependency 8 --improvement 3 --evolution 1
```

For `--first`, use `critical`, `directed` or `mixed`. The optional `--critical` weight takes effect in mixed mode. A stale revision prompts you to review the latest values. Project selection and work mix are saved together in the encrypted local profile. They grant no file access, additional spending or publishing rights.
