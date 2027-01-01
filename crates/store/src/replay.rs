use super::*;
use std::collections::{BTreeMap, HashSet};

pub(super) fn insert(db: &Connection, r: &Record) -> Result<usize> {
    let e = &r.value;
    Ok(db.execute("INSERT OR IGNORE INTO events(project,id,epoch,author,seq,lamport,payload) VALUES (?1,?2,?3,?4,?5,?6,?7)",params![e.project,r.hash(),i64::try_from(e.epoch)?,e.author,i64::try_from(e.seq)?,i64::try_from(e.lamport)?,bytes(r)?])?)
}

pub(super) fn verify(record: &Record, ch: &Charter) -> Result<()> {
    let e = &record.value;
    ensure!(
        e.project == ch.current().project && e.epoch > 0 && e.epoch <= ch.current().epoch,
        "foreign record or future epoch"
    );
    ensure!(
        e.time <= now().saturating_add(300)
            && (1..=i64::MAX as u64 - 1).contains(&e.seq)
            && (1..=i64::MAX as u64 - 1).contains(&e.lamport),
        "invalid event clock"
    );
    ensure!(
        e.parents.len() <= 4096
            && e.parents.iter().all(|k| valid_hash(k))
            && e.parents.windows(2).all(|p| p[0] < p[1]),
        "invalid dependencies"
    );
    let policy = &ch.chain[e.epoch as usize - 1];
    ensure!(
        e.policy == policy.hash() && bytes(record)?.len() <= MAX_RECORD,
        "wrong policy or excessive record size"
    );
    policy.value.grant(&e.author, e.time)?;
    record.verify("event", &e.author)
}

/// Knowledge entries add one note each. Their validation depends only on
/// the grant and note, so inserting one earlier in a clean history changes
/// only the display order. State transitions still need a complete frontier.
///
/// All parents must belong to this epoch and justify the exact clock. Prove
/// that the writer saw its previous event, either directly or through another
/// peer's recent merge. If we cannot prove this cheaply, use full replay.
fn independent_note(db: &Connection, e: &Event) -> Result<bool> {
    if !matches!(e.action, Action::Knowledge { .. }) {
        return Ok(false);
    }
    let epoch = i64::try_from(e.epoch)?;
    let mut query =
        db.prepare_cached("SELECT lamport FROM events WHERE project=?1 AND epoch=?2 AND id=?3")?;
    let mut max = 0u64;
    for id in &e.parents {
        let Some(clock) = query
            .query_row(params![e.project, epoch, id], |r| r.get::<_, i64>(0))
            .optional()?
        else {
            return Ok(false);
        };
        max = max.max(clock.try_into()?);
    }
    if max + 1 != e.lamport {
        return Ok(false);
    }
    if e.seq == 1 {
        return Ok(true);
    }
    let previous: Id = db.query_row(
        "SELECT id FROM events WHERE project=?1 AND epoch=?2 AND author=?3 AND seq=?4",
        params![e.project, epoch, e.author, i64::try_from(e.seq - 1)?],
        |r| r.get(0),
    )?;
    if e.parents.binary_search(&previous).is_ok() {
        return Ok(true);
    }
    let mut parent = db.prepare_cached("SELECT payload FROM events WHERE project=?1 AND id=?2")?;
    for id in e.parents.iter().take(8) {
        let record: Record = load(parent.query_row(params![e.project, id], |r| r.get(0))?)?;
        if record.value.parents.binary_search(&previous).is_ok() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Ingest already verified every new signature. Extending a clean view is
/// safe for an exact continuation and for independent notes with a proven
/// history. Defer other forks, equivocation, holes and policy changes to
/// full replay. No index writes occur until the entire batch is validated.
pub(super) fn extend(db: &Connection, ch: &Charter, batch: &[&Record]) -> Result<bool> {
    let p = ch.current();
    let project = &p.project;
    let pending: i64 =
        db.query_row("SELECT pending FROM projects WHERE id=?1", [project], |r| {
            r.get(0)
        })?;
    // Earlier rows in this transaction must already be proven by the time
    // we inspect a parent. Equal clocks can never reference each other.
    if pending != 0
        || batch.iter().any(|r| r.value.epoch != p.epoch)
        || !batch.is_sorted_by_key(|r| r.value.lamport)
    {
        return Ok(false);
    }
    let mut v = read_view(db, project)?;
    if v.epoch != p.epoch || !v.conflicts.is_empty() {
        return Ok(false);
    }
    let mut frontier = heads(db, project)?;
    let mut lamport = 0u64;
    for id in &frontier {
        let time: i64 = db.query_row(
            "SELECT lamport FROM events WHERE project=?1 AND id=?2",
            params![project, id],
            |r| r.get(0),
        )?;
        lamport = lamport.max(time.try_into()?);
    }
    let mut offsets = Map::<u64>::new();
    for r in batch {
        *offsets.entry(r.value.author.clone()).or_default() += 1;
    }
    let mut seq = Map::<u64>::new();
    for (author, n) in offsets {
        let total: i64 = db.query_row(
            "SELECT count(*) FROM events WHERE project=?1 AND epoch=?2 AND author=?3",
            params![project, i64::try_from(p.epoch)?, author],
            |r| r.get(0),
        )?;
        seq.insert(author, u64::try_from(total)? - n);
    }
    let mut interleaved = false;
    for record in batch {
        let e = &record.value;
        let last = seq.get_mut(&e.author).unwrap();
        if e.seq != *last + 1 {
            return Ok(false);
        }
        if e.parents == frontier {
            if e.lamport != lamport + 1 {
                return Ok(false);
            }
            frontier.clear();
        } else {
            if !independent_note(db, e)? {
                return Ok(false);
            }
            frontier.retain(|id| e.parents.binary_search(id).is_err());
            interleaved |= e.lamport <= lamport;
        }
        *last = e.seq;
        lamport = lamport.max(e.lamport);
        let hash = record.hash();
        if v.apply(&hash, e, p).is_err() {
            return Ok(false);
        }
        frontier.push(hash);
        frontier.sort_unstable();
    }
    if interleaved {
        // Use the exact same tie-break as replay, including earlier epochs
        // and notes created as part of accepted maintenance proposals.
        let mut q =
            db.prepare_cached("SELECT id FROM events WHERE project=?1 ORDER BY epoch,lamport,id")?;
        v.note_order.clear();
        let mut rows = q.query([project])?;
        while let Some(row) = rows.next()? {
            let id = row.get_ref(0)?.as_str()?;
            if v.knowledge.contains_key(id) {
                v.note_order.push(id.to_owned());
            }
        }
    }
    for record in batch {
        index(db, project, &record.hash(), &record.value.action)?;
    }
    store_view(db, &v, &frontier, 0)?;
    Ok(true)
}

pub(super) fn rebuild(db: &Connection, ch: &Charter) -> Result<()> {
    let project = &ch.current().project;
    let mut v = View {
        project: project.clone(),
        ..Default::default()
    };
    let mut pending = 0;
    let mut heads = BTreeSet::new();
    db.execute("DELETE FROM memory WHERE project=?1", [project])?;
    for (i, signed) in ch.chain.iter().enumerate() {
        let p = &signed.value;
        v.epoch = p.epoch;
        heads.clear();
        let mut q = db.prepare_cached(
            "SELECT id,payload FROM events WHERE project=?1 AND epoch=?2 ORDER BY lamport,id",
        )?;
        let rows = q.query_map(params![project, i64::try_from(p.epoch)?], |r| {
            Ok((r.get::<_, Id>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?;
        let mut order = vec![];
        let mut events = Map::new();
        for row in rows {
            let (hash, data) = row?;
            let r: Record = load(data)?;
            ensure!(r.hash() == hash, "damaged event");
            verify(&r, ch)?;
            events.insert(hash.clone(), r.value);
            order.push(hash);
        }
        // Older epochs are closed by the owner's signed causal frontier. An
        // offline writer cannot backdate a new record into an obsolete grant.
        let mut sealed = HashSet::new();
        if let Some(next) = ch.chain.get(i + 1) {
            let mut stack = next.value.history.clone();
            while let Some(k) = stack.pop() {
                if sealed.insert(k.clone()) {
                    if let Some(e) = events.get(&k) {
                        stack.extend(e.parents.iter().cloned());
                    } else {
                        pending += 1;
                    }
                }
            }
        }
        let mut drafts = DraftHistory::default();
        let mut clocks: BTreeMap<Id, (u64, Map<u64>)> = BTreeMap::new();
        let mut used = BTreeSet::new();
        for hash in order {
            let e = &events[&hash];
            if i + 1 != ch.chain.len() && !sealed.contains(&hash) {
                v.conflicts
                    .insert(hash, "outside sealed policy history".into());
                continue;
            }
            if e.parents.iter().any(|k| !clocks.contains_key(k)) {
                pending += 1;
                continue;
            }
            let mut max = 0;
            let mut vector = Map::<u64>::new();
            for parent in &e.parents {
                let (l, vc) = &clocks[parent];
                max = max.max(*l);
                for (node, seq) in vc {
                    let c = vector.entry(node.clone()).or_default();
                    *c = (*c).max(*seq);
                }
            }
            if max + 1 != e.lamport
                || vector.get(&e.author).copied().unwrap_or_default() + 1 != e.seq
                || !used.insert((e.author.clone(), e.seq))
            {
                v.conflicts
                    .insert(hash, "invalid causal clock or equivocation".into());
                continue;
            }
            vector.insert(e.author.clone(), e.seq);
            clocks.insert(hash.clone(), (e.lamport, vector));
            for k in &e.parents {
                heads.remove(k);
            }
            heads.insert(hash.clone());
            match drafts.apply(&mut v, &hash, e, p, &clocks[&hash].1) {
                Ok(()) => index(db, project, &hash, &e.action)?,
                Err(err) => {
                    v.conflicts.insert(hash, err.to_string());
                }
            }
        }
    }
    store_view(db, &v, &heads.into_iter().collect::<Vec<_>>(), pending)
}
