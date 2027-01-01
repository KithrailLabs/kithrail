//! Optional, recipient-initiated delivery. No shared project, directory or
//! financial connection is needed to reach a previously verified publisher.
use super::*;
use kithrail_sync::offers;

pub(super) const OUTBOX: &str = "private-farm/public-outbox/v1";
const MAX_LISTINGS: usize = 64;
const MAX_SOURCES: usize = 8;

impl Runtime {
    pub(super) fn check_offer_sources(&self, rules: &Rules) -> Result<()> {
        if rules.sources.is_empty() {
            return Ok(());
        }
        let peer = self
            .peer
            .as_ref()
            .context("start private peer synchronization")?;
        ensure!(
            rules.sources.len() <= MAX_SOURCES && serde_json::to_vec(rules)?.len() <= 16 * 1024,
            "use at most eight sources and a policy of at most 16 KiB"
        );
        let mut seen = BTreeSet::new();
        for source in &rules.sources {
            peer.check_offer_source(source)?;
            let publisher = &source.value.publisher;
            ensure!(
                rules.publishers.contains(publisher) && seen.insert(publisher),
                "pin one signed contact per verified publisher"
            );
        }
        Ok(())
    }

    fn queued_listings(&self) -> Result<Map<Signed<Listing>>> {
        let mut entries: Map<Signed<Listing>> = self.db.local(OUTBOX)?.unwrap_or_default();
        ensure!(entries.len() <= MAX_LISTINGS, "invalid public outbox");
        let at = now();
        entries.retain(|_, row| at < row.value.expires_at);
        Ok(entries)
    }

    // Publisher commands run under the same state lock as other owner
    // decisions. Only the signed listing survives a restart. No invitation,
    // recipient secret, source bytes or scheduler authorization is stored.
    pub(super) fn queue_public(&self, offer: Offer) -> Result<Value> {
        ensure!(
            self.peer.is_some() && !self.stop.is_cancelled(),
            "peer service unavailable"
        );
        let mut entries = self.queued_listings()?;
        let signed = self.issue_public(offer)?.listing;
        let l = &signed.value;
        if let Some(prior) = entries
            .values()
            .find(|s| s.value.device == l.device && s.value.project == l.project)
        {
            // A repeat is idempotent even when the wall clock has advanced.
            // Preserve the initial listing hash used in a paid inspection.
            prior.verify(LISTING, &self.db.identity().id())?;
            prior.value.check(now())?;
            let mut repeated = signed.value.clone();
            repeated.issued_at = prior.value.issued_at;
            ensure!(
                digest(&repeated) == digest(&prior.value),
                "withdraw the previous listing for this recipient and project first"
            );
            return Ok(json!({"listing":prior,"id":prior.hash(),"duplicate":true}));
        }
        ensure!(
            entries.len() < MAX_LISTINGS
                && entries
                    .values()
                    .filter(|s| s.value.device == l.device)
                    .count()
                    < 32
                && !entries
                    .values()
                    .any(|s| l.agreement.is_some() && s.value.agreement == l.agreement),
            "recipient or outbox limit reached, or agreement already queued"
        );
        let id = signed.hash();
        entries.insert(id.clone(), signed.clone());
        self.db.set_local(OUTBOX, &entries)?;
        Ok(json!({"listing":signed,"id":id,"duplicate":false}))
    }

    pub(super) fn public_outbox(&self) -> Result<Value> {
        let rows = self
            .queued_listings()?
            .into_iter()
            .map(|(id, s)| {
                let l = s.value;
                json!({"id":id,"project":l.project,"device":l.device,"objective":l.objective,
                "mode":l.mode,"expires_at":l.expires_at})
            })
            .collect::<Vec<_>>();
        Ok(json!({"listings":rows}))
    }

    pub(super) fn withdraw_public(&self, id: &str) -> Result<Value> {
        let mut entries = self.queued_listings()?;
        ensure!(
            hash(id) && entries.remove(id).is_some(),
            "unknown or expired listing"
        );
        self.db.set_local(OUTBOX, &entries)?;
        Ok(json!({"withdrawn":id}))
    }

    fn deliver_current(&self, signed: Signed<Listing>, endpoint: &str) -> Result<Vec<u8>> {
        let at = now();
        signed.verify(LISTING, &self.db.identity().id())?;
        let l = &signed.value;
        l.check(at)?;
        let charter = self.db.charter(&l.project)?;
        l.charter(&charter, at)?;
        ensure!(
            l.publisher == self.db.identity().id()
                && charter.current().grant(&l.device, at)?.device.endpoint == endpoint,
            "different recipient or publisher"
        );
        let v = self.access(&l.project)?;
        l.source(&v, 512)?;
        ensure!(
            v.epoch == charter.current().epoch
                && self.db.pending(&v.project)? == 0
                && v.state(&v.tasks[&l.task], at) == State::Ready
        );
        let packet = self.public_envelope(&charter, signed)?;
        ensure!(packet.ticket.is_some() && !self.stop.is_cancelled());
        packet
            .listing
            .value
            .charter(&self.db.charter(&v.project)?, now())?;
        Ok(serde_json::to_vec(&packet)?)
    }

    // Poll one publisher at a time, outside the local file/enrollment
    // watcher. A stalled source never blocks local projects or other work.
    pub(super) async fn pull_public(&self, turn: usize, after: &mut Map<Id>) -> Result<bool> {
        let Some(peer) = &self.peer else {
            return Ok(false);
        };
        let (consent, revision, pin, known) = {
            let state = self.state.lock();
            let public = &state.farm.public;
            let Some(policy) = public.policy(now()) else {
                return Ok(false);
            };
            let rules = &policy.value.rules;
            if rules.sources.is_empty() || self.stop.is_cancelled() {
                return Ok(false);
            }
            self.check_public_policy(&state, &policy.value)?;
            files::directory(&self.home.join(folder(policy)))?;
            let pin = &rules.sources[turn % rules.sources.len()];
            let consent = policy.hash();
            // Send only this publisher's prior listing identifiers. Skip
            // listings whose original offline contact can still be repaired.
            let mut known = BTreeSet::new();
            let mut revisit = false;
            let mut used = 0;
            for entry in public.entries.values().filter(|e| e.consent == consent) {
                used += 1;
                if entry.listing.value.publisher != pin.value.publisher {
                    continue;
                }
                if !entry.revoked && !entry.enrolled && matches!(entry.contact, Contact::Missing) {
                    revisit = true;
                } else {
                    known.insert(entry.listing.hash());
                    // A full project quota can still have an authorized
                    // next task. Keep the peer request bounded to one known
                    // listing per project and handle older replays locally.
                    revisit |= entry.has_slot(rules.max_tasks_per_project)
                        && now() < entry.listing.value.expires_at;
                }
            }
            if !revisit && (used >= usize::from(rules.max_projects) || public.entries.len() >= 256)
            {
                // Resuming after enrollment starts a fresh pass. A new
                // listing may sort before the previous scan position.
                after.remove(&pin.hash());
                return Ok(false);
            }
            (consent, state.farm.revision, pin.clone(), known)
        };
        let route = pin.hash();
        let Some(bytes) = peer
            .fetch_offer(&pin, after.get(&route).cloned(), known)
            .await?
        else {
            after.remove(&route);
            return Ok(false);
        };
        let packet: Delivery = serde_json::from_slice(&bytes)?;
        packet.listing.verify(LISTING, &pin.value.publisher)?;
        ensure!(
            packet.listing.value.publisher == pin.value.publisher
                && packet.listing.value.device == self.db.identity().id()
        );
        // An ineligible item cannot starve later signed offers. Cursors are
        // transient, scoped by source and bounded across policy changes.
        if after.len() >= MAX_SOURCES && !after.contains_key(&route) {
            after.clear();
        }
        after.insert(route, packet.listing.hash());
        let ticket = packet.ticket.as_ref().context("missing publisher route")?;
        ticket.verify(CONTACT, &pin.value.publisher)?;
        ensure!(
            pin.value
                .matches(&kithrail_sync::Address::from_ticket(&ticket.value)?)
        );
        let mut state = self.state.lock();
        let current = state.farm.public.policy(now()).context("pickup stopped")?;
        ensure!(
            current.hash() == consent
                && state.farm.revision == revision
                && !self.stop.is_cancelled(),
            "public authority changed during delivery"
        );
        files::directory(&self.home.join(folder(current)))?;
        peer.check_offer_source(&pin)?;
        self.receive_public(&mut state, packet)?;
        Ok(true)
    }

    pub(crate) async fn watch_offer_sources(self: Arc<Self>) {
        if self.peer.is_none() {
            return;
        }
        let mut after = Map::new();
        let mut turn = 0usize;
        let mut interval = tokio::time::interval(Duration::from_secs(15));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = self.stop.cancelled() => return,
                _ = interval.tick() => {}
            }
            tokio::select! {
                _ = self.stop.cancelled() => return,
                _ = self.pull_public(turn, &mut after) => {}
            }
            turn = turn.wrapping_add(1);
        }
    }
}

impl offers::Handler for Runtime {
    fn public_offer(
        &self,
        device: &str,
        endpoint: &str,
        after: Option<&str>,
        known: &BTreeSet<Id>,
    ) -> Result<Option<Vec<u8>>> {
        ensure!(!self.stop.is_cancelled());
        for (id, signed) in self.queued_listings()? {
            if signed.value.device != device
                || after.is_some_and(|cursor| id.as_str() <= cursor)
                || known.contains(&id)
                || id != signed.hash()
            {
                continue;
            }
            // No remote error details or inventory. Ignore an expired,
            // revoked or obsolete record without hiding the next valid one.
            if let Ok(bytes) = self.deliver_current(signed, endpoint) {
                // Serialize only the final withdrawal check with the owner.
                // A slow project check cannot hold the scheduling lock.
                let _guard = self.state.lock();
                ensure!(
                    !self.stop.is_cancelled()
                        && self
                            .queued_listings()?
                            .get(&id)
                            .is_some_and(|s| s.hash() == id)
                );
                return Ok(Some(bytes));
            }
        }
        Ok(None)
    }
}
