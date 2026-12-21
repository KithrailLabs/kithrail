//! The installation that signed a project's genesis is its organization owner.
//! Never replicate the audience, other project metadata or a cross-project ID.
use super::*;

#[derive(Serialize, Debug)]
pub struct Audience {
    pub projects: Vec<Destination>,
    pub expected: Id,
}
#[derive(Serialize, Debug)]
pub struct Destination {
    pub id: Id,
    pub name: String,
    pub members: Vec<Id>,
    pub policy: Id,
    pub previous: Option<Id>,
}

pub(super) fn owner_paused(db: &Connection) -> Result<bool> {
    Ok(db
        .query_row(
            "SELECT data FROM local WHERE id='organization_paused'",
            [],
            |r| r.get(0),
        )
        .optional()?
        .map(load::<bool>)
        .transpose()?
        .unwrap_or_default())
}

impl Store {
    fn owned(&self, db: &Connection) -> Result<Vec<(Id, Charter)>> {
        let mut stmt = db.prepare("SELECT id,charter FROM projects ORDER BY id")?;
        let mut rows = stmt.query([])?;
        let mut owned = Vec::new();
        let who = self.who.id();
        while let Some(row) = rows.next()? {
            let charter: Charter = load(row.get(1)?)?;
            if charter.current().owner == who {
                owned.push((row.get(0)?, charter));
            }
        }
        Ok(owned)
    }
    fn audience_tx(&self, db: &Connection) -> Result<Audience> {
        let mut projects = Vec::new();
        for (id, ch) in self.owned(db)? {
            let policy = ch.current();
            // An expired member might still have the old epoch key.
            ensure!(
                policy.grants.values().all(|g| g.active(now())),
                "waiting for expired device grants to rotate"
            );
            let v = read_view(db, &id)?;
            ensure!(v.spec.version > 0, "project unavailable");
            projects.push(Destination {
                id,
                name: v.spec.name,
                members: policy.grants.keys().cloned().collect(),
                policy: ch.head(),
                previous: v
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.announcement)
                    .map(|m| m.id.clone()),
            });
        }
        ensure!(!projects.is_empty(), "this device does not own projects");
        let expected = digest(&("announcement audience/v1", self.who.id(), &projects));
        Ok(Audience { projects, expected })
    }
    pub fn audience(&self) -> Result<Audience> {
        self.audience_tx(&*self.db()?)
    }
    /// The token also binds the last announcement in each scope, so resending
    /// after a lost acknowledgement cannot duplicate an earlier successful send.
    pub fn announce(&self, expected: &str, text: String) -> Result<Vec<Id>> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let audience = self.audience_tx(&tx)?;
        ensure!(
            expected == audience.expected,
            "audience or history changed. Review the recipients again"
        );
        let mut affected = vec![];
        for p in audience.projects {
            self.append_tx(&tx, &p.id, Action::Announcement { text: text.clone() })?;
            affected.push(p.id);
        }
        tx.commit()?;
        Ok(affected)
    }
    pub fn pause_owned(&self, paused: bool) -> Result<Vec<Id>> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let mut affected = vec![];
        for (id, _) in self.owned(&tx)? {
            self.append_tx(&tx, &id, Action::OrganizationPause { paused })?;
            affected.push(id);
        }
        ensure!(!affected.is_empty(), "this device does not own projects");
        tx.execute(
            "INSERT OR REPLACE INTO local(id,data) VALUES('organization_paused',?1)",
            params![bytes(&paused)?],
        )?;
        tx.commit()?;
        Ok(affected)
    }
}
