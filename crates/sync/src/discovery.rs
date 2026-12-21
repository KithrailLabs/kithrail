//! Project-specific, device-signed contact referrals. A single introduction
//! is sufficient. No peer can advertise another device's address for it.
use super::*;
use kithrail_identity::Signed;
const DOMAIN: &str = "kithrail/peer-contact/v1";
const LIFETIME: u64 = 24 * 3600;
const REFRESH: u64 = 6 * 3600;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Contact {
    pub project: Id,
    pub author: Id,
    pub addr: EndpointAddr,
    pub issued: u64,
}
pub(super) type Card = Signed<Contact>;
fn key(project: &str) -> Id {
    format!("contact-cards/{project}")
}
impl Contact {
    fn valid(&self, ch: &Charter, at: u64) -> bool {
        self.project == ch.current().project
            && self.issued <= at.saturating_add(300)
            && self.issued.saturating_add(LIFETIME) > at
            && ch
                .current()
                .grant(&self.author, at)
                .is_ok_and(|g| g.device.endpoint == self.addr.id.to_string())
    }
}
impl Server {
    pub(super) fn validate_address(&self, addr: &EndpointAddr) -> Result<()> {
        if self.loopback.is_some() {
            ensure!(
                addr.addrs.len() == 1
                    && addr
                        .ip_addrs()
                        .any(|a| a.is_ipv4() && a.ip().is_loopback() && a.port() != 0),
                "local rehearsal accepts only loopback contacts"
            );
        }
        ensure!(
            addr.addrs.len() <= 24
                && addr
                    .relay_urls()
                    .all(|url| Some(url) == self.relay.as_ref()),
            "unapproved relay or too many addresses"
        );
        Ok(())
    }
    pub(super) fn sign_address(&self, address: Address) -> Card {
        let me = self.db.identity();
        me.sign(
            DOMAIN,
            Contact {
                project: address.project,
                author: me.id(),
                addr: address.addr,
                issued: now(),
            },
        )
    }
    pub(super) fn cards(&self, ch: &Charter) -> Result<Map<Card>> {
        let mut entries: Map<Card> = self
            .db
            .local(&key(&ch.current().project))?
            .unwrap_or_default();
        let at = now();
        entries.retain(|_, record| {
            record.value.valid(ch, at) && self.validate_address(&record.value.addr).is_ok()
        });
        Ok(entries)
    }
    pub(super) fn learn(&self, ch: &Charter, cards: Vec<Card>) -> Result<()> {
        if cards.is_empty() {
            return Ok(());
        }
        ensure!(cards.len() <= 256, "too many contact referrals");
        let _lock = self
            .peer_lock
            .lock()
            .map_err(|_| anyhow::anyhow!("contact book unavailable"))?;
        let mut known = self.cards(ch)?;
        let mut changed = Vec::new();
        let at = now();
        let me = self.db.identity().id();
        for card in cards {
            let info = &card.value;
            if info.author == me
                || !info.valid(ch, at)
                || self.validate_address(&info.addr).is_err()
            {
                continue;
            }
            if let Some(old) = known.get(&info.author)
                && (old.value.issued >= info.issued
                    || (old.value.addr == info.addr
                        && old.value.issued.saturating_add(REFRESH) > info.issued))
            {
                continue;
            }
            if card.verify(DOMAIN, &info.author).is_err() {
                continue;
            }
            self.lookup.add_endpoint_info(info.addr.clone());
            changed.push(info.addr.id);
            known.insert(info.author.clone(), card);
        }
        if !changed.is_empty() {
            self.db.set_local(&key(&ch.current().project), &known)?;
            for endpoint in changed {
                self.wake.signal_peer(&ch.current().project, endpoint);
            }
        }
        Ok(())
    }
    pub(super) fn referrals(
        &self,
        ch: &Charter,
        requester: &str,
        known: Map<u64>,
    ) -> Result<Vec<Card>> {
        ensure!(known.len() <= 256, "too many contacts");
        Ok(self
            .cards(ch)?
            .into_iter()
            .filter_map(|(id, card)| {
                (id != requester && known.get(&id).is_none_or(|t| *t < card.value.issued))
                    .then_some(card)
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_core::{Grant, ProjectSpec, Role};
    use kithrail_identity::Identity;
    #[tokio::test]
    async fn only_live_self_signed_referrals_enter_the_contact_book() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path().join("owner"), Identity::generate())?;
        let p = db.create(ProjectSpec::observe("Pilot", "Share project contacts"))?;
        let alice = Identity::generate();
        let bob = Identity::generate();
        for id in [&alice, &bob] {
            db.invite(
                &p,
                Grant {
                    device: id.device(),
                    role: Role::Executor,
                    expires: 0,
                    trusted: false,
                },
                600,
            )?;
        }
        let ch = db.charter(&p)?;
        let s = Server {
            activity: Default::default(),
            loopback: None,
            custom_network: false,
            db: db.clone(),
            wake: Arc::default(),
            lookup: MemoryLookup::new(),
            slots: Arc::new(Semaphore::new(1)),
            relay: None,
            peer_lock: Arc::new(std::sync::Mutex::new(())),
        };
        let info = Contact {
            project: p.clone(),
            author: alice.id(),
            addr: EndpointAddr::new(alice.device().endpoint.parse()?),
            issued: now(),
        };
        let mut expired = info.clone();
        expired.issued -= LIFETIME;
        let mut other = info.clone();
        other.project = "unrelated".into();
        let mut wrong = info.clone();
        wrong.addr = EndpointAddr::new(bob.device().endpoint.parse()?);
        s.learn(
            &ch,
            vec![
                bob.sign(DOMAIN, info.clone()),
                alice.sign(DOMAIN, expired),
                alice.sign(DOMAIN, other),
                alice.sign(DOMAIN, wrong),
            ],
        )?;
        assert!(s.cards(&ch)?.is_empty());
        s.learn(&ch, vec![alice.sign(DOMAIN, info)])?;
        assert_eq!(s.cards(&ch)?.len(), 1);
        db.revoke(&p, &alice.id())?;
        assert!(s.cards(&db.charter(&p)?)?.is_empty());
        Ok(())
    }
}
