//! Bounded history pages for the local desktop, read from the signed projection.
//! Keep the complete view for scheduling and review. Decrypt private messages
//! for the two participants only, after selecting the requested conversation.
use super::*;

#[derive(Serialize)]
pub(crate) struct Page<T> {
    pub items: Vec<T>,
    pub more: bool,
}

fn belongs(channel: &Channel, m: &Message, node: &str) -> bool {
    match (channel, &m.channel) {
        (Channel::Direct(peer), Channel::Direct(to)) => {
            (m.author == node && to == peer) || (&m.author == peer && to == node)
        }
        (Channel::Task(k), Channel::Assistance(a)) => k == a,
        _ => channel == &m.channel,
    }
}

impl Runtime {
    pub(crate) fn messages(
        &self,
        v: &View,
        channel: Option<&Channel>,
        before: Option<&str>,
    ) -> Result<Page<Message>> {
        let node = self.db.identity().id();
        let mut cursor = before;
        let mut page = Page {
            items: vec![],
            more: false,
        };
        let mut bytes = 0;
        let count = if channel.is_some() { 80 } else { 500 };
        for m in v.messages.iter().rev() {
            if channel.is_some_and(|ch| !belongs(ch, m, &node)) {
                continue;
            }
            let direct = if let Channel::Direct(to) = &m.channel {
                if m.author != node && to != &node {
                    continue;
                }
                true
            } else {
                false
            };
            if let Some(older) = cursor {
                if m.id == older {
                    cursor = None;
                }
                continue;
            }
            let mut entry = m.clone();
            if direct {
                let Ok(text) = self.db.identity().read_direct(&v.project, &entry.text) else {
                    continue;
                };
                entry.text = text;
            }
            bytes += serde_json::to_vec(&entry)?.len() + 1;
            if page.items.len() >= count || (bytes > 1024 * 1024 && !page.items.is_empty()) {
                page.more = true;
                break;
            }
            page.items.push(entry);
        }
        ensure!(
            cursor.is_none(),
            "The conversation changed. Reopen this channel."
        );
        page.items.reverse();
        Ok(page)
    }
}

pub(crate) fn decisions(v: &View, before: Option<&str>) -> Result<Page<(Id, Note)>> {
    let mut page = Page {
        items: vec![],
        more: false,
    };
    let mut cursor = before;
    let mut bytes = 0;
    let mut order = v.note_order.clone();
    if order.len() != v.knowledge.len() {
        // A projection from before the chronological index was introduced.
        let present = order.iter().collect::<std::collections::BTreeSet<_>>();
        let mut missing: Vec<_> = v
            .knowledge
            .keys()
            .filter(|id| !present.contains(id))
            .cloned()
            .collect();
        missing.append(&mut order);
        order = missing;
    }
    for id in order.into_iter().rev() {
        if let Some(older) = cursor {
            if id == older {
                cursor = None;
            }
            continue;
        }
        let Some(note) = v.knowledge.get(&id) else {
            continue;
        };
        bytes += id.len() + serde_json::to_vec(note)?.len() + 8;
        if page.items.len() >= 64 || (bytes > 1024 * 1024 && !page.items.is_empty()) {
            page.more = true;
            break;
        }
        page.items.push((id, note.clone()));
    }
    ensure!(
        cursor.is_none(),
        "Project memory changed. Reopen the memory list."
    );
    Ok(page)
}
