//! A maintainer's direction is attached to the round it opened. Ordinary
//! chat can add context but cannot replace or impersonate that direction.
use super::*;

/// Older projections intentionally store all task messages alike. Look
/// up the typed event by its accepted ID, not by a title, text search or
/// wall clock. Ignore rejected records that did not enter the projection.
fn direction<'v>(
    db: &Store,
    view: &'v View,
    task: &Task,
) -> Result<(Option<&'v str>, &'v [Message])> {
    if task.cancelled
        || view
            .objectives
            .get(&task.objective)
            .is_none_or(|o| o.revision != task.revision)
    {
        return Ok((None, &[]));
    }
    if task.round == 0 {
        return Ok((None, &view.messages));
    }
    for (index, message) in view.messages.iter().enumerate().rev() {
        let Channel::Task(source) = &message.channel else {
            continue;
        };
        if message.agent.is_some()
            || (source != &task.id
                && (task.work.depends.is_empty()
                    || view.tasks.get(source).is_none_or(|t| {
                        t.objective != task.objective || t.revision != task.revision
                    })))
        {
            continue;
        }
        let mut records = db.records(&view.project, std::slice::from_ref(&message.id))?;
        let record = records.pop().context("missing task message")?;
        let (id, round, text, propagated) = match &record.value.action {
            Action::Answer {
                task, round, text, ..
            } => (task, round, text, false),
            Action::Reopen {
                task,
                round,
                reason,
                accepted,
            } => (task, round, reason, accepted.is_some()),
            Action::ReopenAfterCheck {
                task,
                round,
                reason,
                ..
            } => (task, round, reason, false),
            _ => continue,
        };
        ensure!(
            record.hash() == message.id
                && record.value.project == view.project
                && record.value.author == message.author
                && id == source
                && *text == message.text,
            "task guidance does not match its signed record"
        );
        let newer = &view.messages[index + 1..];
        if id == &task.id && round.checked_add(1) == Some(task.round) {
            return Ok((Some(&message.text), newer));
        }
        // Reopening an accepted prerequisite also starts a new round
        // here. Keep subsequent discussion but do not copy its direction.
        if propagated && view.dependents(source).contains(&task.id) {
            return Ok((None, newer));
        }
    }
    Ok((None, &[]))
}

/// Only the open task needs its full guidance, including messages outside
/// the dashboard's recent discussion window.
pub(crate) fn focused(db: &Store, view: &View, id: &str) -> Result<Option<Value>> {
    let Some(task) = view.tasks.get(id) else {
        return Ok(None);
    };
    let (text, _) = direction(db, view, task)?;
    Ok(text.map(|text| json!({"task":id, "round":task.round, "text":text})))
}

pub(crate) fn task_context(
    db: &Store,
    view: &View,
    task: &Task,
    writer: bool,
    budget: usize,
    data: &mut Value,
) -> Result<()> {
    let (current, recent) = direction(db, view, task)?;
    if let Some(text) = current {
        data["maintainer_guidance"] = objective_excerpt(text, "", budget)
            .context("task guidance does not fit the context")?;
    }
    if writer {
        // Reviewers must not see prior discussion, agent identities or votes.
        // Only include ordinary conversation since the last direct answer.
        data["discussion"] = json!(recent.iter().rev()
            .filter(|m| matches!(&m.channel, Channel::Task(id) | Channel::Assistance(id) if id == &task.id))
            .take(4)
            .map(|m| m.text.chars().take(400).collect::<String>())
            .collect::<Vec<_>>());
    }
    Ok(())
}
