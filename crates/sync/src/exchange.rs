//! A peer may disappear partway through an authenticated exchange. Retry
//! once on a busy or interrupted control stream or a membership change.
//! The outer session deadline covers both attempts and all artifact data.
use super::*;

pub(super) const IDLE: Duration = Duration::from_secs(5);

#[derive(Debug)]
enum Retry {
    Stalled,
    Interrupted,
    PolicyChanged,
}
impl fmt::Display for Retry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Stalled => "peer stopped responding",
            Self::Interrupted => "peer busy or disconnected during inventory",
            Self::PolicyChanged => "membership changed during sync",
        })
    }
}
impl std::error::Error for Retry {}

pub(super) struct Exchange {
    db: Store,
    pub conn: Connection,
    project: Id,
    idle: Option<Duration>,
}

impl Exchange {
    // Cancel the unresponsive stream and connection before the next attempt.
    // A slow peer that keeps sending records retains the normal session limit.
    async fn wait<T>(&self, io: impl Future<Output = Result<T>>) -> Result<T> {
        match self.idle {
            None => io.await,
            Some(duration) => match timeout(duration, io).await {
                Ok(Err(error)) => {
                    // Inspect the authenticated transport close, never the
                    // text of a protocol or verification error. A denial or
                    // malformed response must not become a new request.
                    use iroh::endpoint::ConnectionError;
                    match self.conn.close_reason() {
                        Some(ConnectionError::ApplicationClosed(closed))
                            if closed.error_code == 1u32.into()
                                && &closed.reason[..] == b"busy" =>
                        {
                            Err(Retry::Interrupted.into())
                        }
                        Some(ConnectionError::TimedOut | ConnectionError::Reset) => {
                            Err(Retry::Interrupted.into())
                        }
                        _ => Err(error),
                    }
                }
                Ok(result) => result,
                Err(_) => {
                    self.conn.close(1u32.into(), b"stalled");
                    Err(Retry::Stalled.into())
                }
            },
        }
    }

    pub async fn request(&self, query: Query) -> Result<Answer> {
        let phase = match &query {
            Query::Index { .. } => "inventory",
            Query::Wake => "notification",
            Query::Page { .. } => "page",
            Query::Records { .. } => "records",
            Query::Blob { .. } => "artifact",
        };
        let answer = timed(phase, self.send(query)).await?;
        if matches!(answer, Answer::Refresh) {
            self.conn.close(1u32.into(), b"policy changed");
            return Err(Retry::PolicyChanged.into());
        }
        Ok(answer)
    }

    async fn send(&self, query: Query) -> Result<Answer> {
        let data = serde_json::to_vec(&Request {
            project: self.project.clone(),
            query,
        })?;
        ensure!(
            self.db.reserve_peer_payload(data.len() as u64)?,
            "peer transfer allowance exhausted"
        );
        let mut rx = self
            .wait(async {
                let (mut tx, rx) = self.conn.open_bi().await?;
                tx.write_all(&data).await?;
                tx.finish()?;
                Ok(rx)
            })
            .await?;
        let mut bytes = Vec::new();
        while let Some(chunk) = self
            .wait(async { Ok(rx.read_chunk(PACKET_LIMIT + 1 - bytes.len()).await?) })
            .await?
        {
            ensure!(
                chunk.len() <= PACKET_LIMIT - bytes.len(),
                "manifest too large"
            );
            ensure!(
                self.db.reserve_peer_payload(chunk.len() as u64)?,
                "peer transfer allowance exhausted"
            );
            bytes.extend_from_slice(&chunk);
        }
        Ok(serde_json::from_slice(&bytes)?)
    }
}

type InventoryResult = (Exchange, Vec<(Id, u64)>);

impl Peer {
    pub(super) async fn inventory(
        &self,
        a: &Address,
        progress: &mut Progress,
        idle: Duration,
    ) -> Result<InventoryResult> {
        match self.exchange(a, progress, Some(idle)).await {
            Err(e) if e.is::<Retry>() => {
                // Give occupied slots time to drain, within the original
                // session deadline. Check the grant again after this delay.
                if matches!(e.downcast_ref::<Retry>(), Some(Retry::Interrupted)) {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                // Re-resolve a signed contact if the port changed. Never
                // redirect the retry to a different project or identity.
                let fresh = self
                    .contacts(&a.project)?
                    .into_iter()
                    .find(|new| new.addr.id == a.addr.id);
                let result = self
                    .exchange(fresh.as_ref().unwrap_or(a), progress, None)
                    .await?;
                progress.reconnected = true;
                Ok(result)
            }
            result => result,
        }
    }

    async fn exchange(
        &self,
        a: &Address,
        progress: &mut Progress,
        idle: Option<Duration>,
    ) -> Result<InventoryResult> {
        let db = &self.server.db;
        let p = &a.project;
        let endpoint = a.addr.id.to_string();
        let ch = db.charter(p)?;
        ch.current().grant(&db.identity().id(), now())?;
        ensure!(
            member(&ch, &endpoint) && a.addr.id != self.addr().id,
            "peer is not a different enrolled device"
        );
        self.server.validate_address(&a.addr)?;
        let connecting = timed(
            "connect",
            self.router.endpoint().connect(a.addr.clone(), ALPN),
        );
        // A stale ticket can accept UDP packets without ever completing a
        // handshake. Apply the initial idle limit here too, so inventory can
        // recheck membership and resolve a fresher contact within the same
        // session. Auth failures still return immediately, without a retry.
        let conn = match idle {
            Some(limit) => timeout(limit, connecting)
                .await
                .map_err(|_| Retry::Stalled)??,
            None => connecting.await?,
        };
        let current = db.charter(p)?;
        current.current().grant(&db.identity().id(), now())?;
        ensure!(member(&current, &endpoint), "peer grant expired");
        if current.head() != ch.head() {
            conn.close(1u32.into(), b"policy changed");
            return Err(Retry::PolicyChanged.into());
        }
        let mut session = Exchange {
            db: self.server.db.clone(),
            conn,
            project: p.to_owned(),
            idle,
        };
        let known = self
            .server
            .cards(&ch)?
            .into_iter()
            .map(|(id, c)| (id, c.value.issued))
            .collect();
        let contact = Box::new(self.server.sign_address(self.address(p)));
        let nonce = kithrail_core::digest(&kithrail_core::id());
        let Answer::Index {
            policy,
            confirmation,
            summary,
            contacts,
            supports_wake,
            activity,
        } = session
            .request(Query::Index {
                challenge: Some(nonce.clone()),
                head: ch.head(),
                contact,
                known,
            })
            .await?
        else {
            bail!("membership denied")
        };
        let mut behind = false;
        if let Some(new) = policy {
            if new.chain.len() >= ch.chain.len() {
                progress.changed |= db.update(p, &new)?;
                new.current().grant(&db.identity().id(), now())?;
            } else {
                behind = true;
                ensure!(
                    !new.chain.is_empty() && ch.chain[new.chain.len() - 1].hash() == new.head(),
                    "incompatible policy"
                );
            }
        }
        let current = db.charter(p)?;
        current.current().grant(&db.identity().id(), now())?;
        self.server.learn(&current, contacts)?;
        if let Some(receipt) = confirmation {
            // Optional observations must never hold up signed project events.
            let _ = self
                .server
                .remember_confirmation(&current, &endpoint, &nonce, *receipt);
        }
        progress.activity = ActivityHint::filtered(activity);
        // Retain a manually supplied endpoint after a successful handshake.
        // Relayed referrals expire unless the author refreshes them.
        if !self
            .server
            .cards(&current)?
            .values()
            .any(|c| c.value.addr.id == a.addr.id)
        {
            self.pair(a)?;
        }
        let local = Inventory::new(db, p, current.head())?;
        let (needed, missing_records) = local.receive(db, &session, summary, progress).await?;
        // Gossip membership takes time to rebuild after a partition. Wake the
        // authenticated peer on this connection without pushing any data.
        // It still initiates its own pull and applies its own limits.
        if supports_wake && (behind || missing_records) && member(&current, &a.addr.id.to_string())
        {
            let Answer::Acknowledged = session.request(Query::Wake).await? else {
                bail!("unexpected wake response")
            };
        }
        // Nothing beyond this point is retried. In particular the same
        // artifact cannot be requested twice against a single reservation.
        session.idle = None;
        Ok((session, needed))
    }
}

// Optional latency diagnostics expose neither addresses nor project contents.
async fn timed<T, E>(
    phase: &'static str,
    request: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let started = std::time::Instant::now();
    let answer = request.await;
    let elapsed = started.elapsed();
    if elapsed >= Duration::from_secs(2) {
        tracing::debug!(target: "kithrail_sync::timing", phase, millis = elapsed.as_millis() as u64, success = answer.is_ok(), "slow exchange");
    }
    answer
}

#[cfg(test)]
mod tests;
