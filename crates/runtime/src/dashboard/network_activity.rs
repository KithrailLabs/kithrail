//! Optional read-only activity from the local Kithrail relay. Never accept
//! an endpoint, method, wallet, project ID or request body from the webview.
//! This checks consistency with the relay's head, not a new consensus proof.
use crate::{Runtime, rewards::ActivityPairing};
use anyhow::{Context, Result, ensure};
use kithrail_core::{Id, Map, Role, View, digest, valid_hash};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc, time::Duration};

const HOUR: u64 = 3_600;
const PAGE: u64 = 12;
const MAX_PAGE: usize = 4 * 1024 * 1024;
const MAX_TOTAL: usize = 32 * 1024 * 1024;
const UNAVAILABLE: &str = "Cannot reach the local Kithrail relay on port 8545.";
const INVALID: &str =
    "The relay returned inconsistent or incomplete activity. Refresh to try again.";
const PRUNED: &str = "The relay no longer has the full hour. Use a relay with retained history.";
const BUSY: &str = "The network is catching up. Wait for a current quorum before refreshing.";
static READ: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

#[derive(Deserialize)]
struct Reply<T> {
    jsonrpc: String,
    id: u64,
    result: T,
    error: Option<Value>,
}
impl<T> Reply<T> {
    fn take(self, id: u64) -> Result<T> {
        ensure!(
            self.jsonrpc == "2.0" && self.id == id && self.error.is_none(),
            INVALID
        );
        Ok(self.result)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    chain_id: u64,
    chain: String,
    registry_root: String,
    height: u64,
    block_hash: String,
    timestamp: u64,
    genesis_time: u64,
    heartbeat_seconds: u64,
    clock_rate: u64,
    first_retained: u64,
    quorum: bool,
    consistency_error: Option<String>,
    highest_reported: Option<u64>,
    // Optional relay fields. A malformed disclosure must not invalidate
    // the separate completed-hour counts. Never forward these objects.
    #[serde(default)]
    execution_version: Value,
    #[serde(default)]
    founder: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Block {
    number: String,
    hash: String,
    parent_hash: String,
    timestamp: String,
    transactions: u32,
    kithrail: Details,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Details {
    finalized: bool,
    proposer: String,
    farm_actions: u32,
    work: Vec<Entry>,
}

mod projects;
use projects::{Entry, Work};

fn hash(s: &str) -> bool {
    s.strip_prefix("0x").is_some_and(kithrail_core::valid_hash)
}

fn quantity(s: &str) -> Result<u64> {
    let hex = s.strip_prefix("0x").context(INVALID)?;
    ensure!(
        hex.len() <= 16
            && (hex.len() == 1 || !hex.starts_with('0'))
            && hex.bytes().all(|b| b.is_ascii_hexdigit()),
        INVALID
    );
    u64::from_str_radix(hex, 16).context(INVALID)
}

impl Status {
    fn maintenance(&self) -> Value {
        if self.founder.is_null() {
            return Value::Null;
        }
        self.fee_fields()
            .unwrap_or_else(|| json!({"status":"unavailable"}))
    }

    // This is a bounded display projection of the private v4 charter.
    // A challenge can change the latest decision without confirming work.
    fn fee_fields(&self) -> Option<Value> {
        let fee = &self.founder;
        let status = fee["status"].as_str()?;
        let collecting = match status {
            "nominated" | "suspended" => false,
            "collecting" | "challenged" | "notice" => true,
            _ => return None,
        };
        let version = self.execution_version.as_u64()?;
        let rate = fee["basisPoints"].as_u64()?;
        let activated = fee["activatedAt"].as_u64()?;
        let changed = fee["changedAt"].as_u64()?;
        let work = fee["lastVerifiedWorkAt"].as_u64()?;
        let revision = fee["revision"].as_u64()?;
        if fee.get("invalid").is_some()
            || rate != 100
            || fee["collecting"].as_bool()? != collecting
            || (revision == 0) != (changed == 0)
            || work > changed
            || changed > self.timestamp
        {
            return None;
        }
        if status == "nominated" {
            if !(1..=4).contains(&version) || activated != 0 || revision != 0 {
                return None;
            }
        } else if version != 4
            || activated <= self.genesis_time
            || activated > self.timestamp
            || (revision == 0 && status != "collecting")
            || (changed > 0 && changed < activated)
            || (work > 0 && work < activated)
        {
            return None;
        }
        Some(
            json!({"status":status,"collecting":collecting,"basis_points":rate,
            "last_work":(work != 0).then_some(work)}),
        )
    }

    fn end(&self) -> Result<u64> {
        crate::rewards::check_private_chain(self.chain_id)?;
        ensure!(
            self.quorum
                && self.consistency_error.is_none()
                && self.highest_reported.is_none_or(|h| h <= self.height),
            BUSY
        );
        ensure!(
            hash(&self.chain)
                && hash(&self.block_hash)
                && hash(&self.registry_root)
                && self.first_retained > 0
                && self.first_retained <= self.height.saturating_add(1)
                && (1..=60).contains(&self.heartbeat_seconds)
                && (1..=240).contains(&self.clock_rate)
                && self.timestamp < 253_402_300_800 - HOUR,
            INVALID
        );
        let elapsed = self
            .timestamp
            .checked_sub(self.genesis_time)
            .context(INVALID)?;
        ensure!(
            (self.height > 0 || elapsed == 0)
                && elapsed.is_multiple_of(self.clock_rate)
                && self.height <= elapsed / self.interval(),
            INVALID
        );
        Ok(self.timestamp - elapsed % HOUR)
    }

    fn interval(&self) -> u64 {
        self.heartbeat_seconds * self.clock_rate
    }
}

#[derive(Default, Serialize)]
struct Totals {
    #[serde(skip)]
    work: Map<Work>,
    #[serde(skip)]
    overall: Work,
    blocks: u64,
    transactions: u64,
    farm_actions: u64,
    proposers: usize,
    intervals: [u64; 6],
}

// Walk backward from a specific status hash. The immediate predecessor of
// the start (or the minimum block separation) must prove coverage. A missed
// slot is fine. A missing block or a truncated batch is not an empty hour.
struct Scan<'a> {
    head: &'a Status,
    start: u64,
    end: u64,
    height: u64,
    expected: String,
    latest: u64,
    totals: Totals,
    proposers: BTreeSet<String>,
}

impl<'a> Scan<'a> {
    fn new(head: &'a Status, end: u64) -> Self {
        Self {
            head,
            start: end - HOUR,
            end,
            height: head.height,
            expected: head.block_hash.clone(),
            latest: head.timestamp,
            totals: Totals::default(),
            proposers: BTreeSet::new(),
        }
    }
    fn next(&self) -> Result<Option<u64>> {
        if self.height == 0 || self.latest < self.start {
            return Ok(None);
        }
        ensure!(self.height >= self.head.first_retained, PRUNED);
        Ok(Some(
            self.height
                .saturating_sub(PAGE - 1)
                .max(self.head.first_retained),
        ))
    }
    fn include(&mut self, block: Block) -> Result<()> {
        let time = quantity(&block.timestamp)?;
        let interval = self.head.interval();
        let detail = block.kithrail;
        ensure!(
            block.hash == self.expected
                && quantity(&block.number)? == self.height
                && block.parent_hash != block.hash
                && hash(&block.parent_hash)
                && hash(&detail.proposer)
                && detail.finalized
                && block.transactions <= 64
                && detail.farm_actions <= 256
                && detail.work.len() <= detail.farm_actions as usize
                && time <= self.latest
                && (self.height != self.head.height || time == self.latest)
                && time >= self.head.genesis_time
                && (time - self.head.genesis_time).is_multiple_of(self.head.clock_rate)
                && (time - self.head.genesis_time) / interval >= self.height,
            INVALID
        );
        if (self.start..self.end).contains(&time) {
            self.proposers.insert(detail.proposer);
            self.totals.proposers = self.proposers.len();
            self.totals.blocks += 1;
            self.totals.farm_actions += u64::from(detail.farm_actions);
            let tx = u64::from(block.transactions);
            self.totals.transactions += tx;
            self.totals.intervals[((time - self.start) / 600) as usize] += tx;
            for entry in detail.work {
                entry.validate()?;
                self.totals.overall.observe(&entry);
                self.totals
                    .work
                    .entry(entry.outcome.clone())
                    .or_default()
                    .observe(&entry);
            }
        } else {
            ensure!(detail.work.is_empty(), INVALID);
        }
        self.expected = block.parent_hash;
        self.height -= 1;
        self.latest = time - interval;
        Ok(())
    }
    fn page(&mut self, first: u64, mut replies: Vec<Reply<Block>>) -> Result<()> {
        // JSON-RPC allows responses in any order.
        ensure!(replies.len() as u64 == self.height - first + 1, INVALID);
        replies.sort_unstable_by_key(|r| std::cmp::Reverse(r.id));
        for reply in replies {
            self.include(reply.take(self.height)?)?;
        }
        Ok(())
    }
}

struct Relay {
    client: Client,
    port: u16,
    remaining: usize,
}

impl Relay {
    async fn read<T: DeserializeOwned>(&mut self, message: Value) -> Result<T> {
        let mut response = self
            .client
            .post(format!("http://127.0.0.1:{}/activity", self.port))
            .header("X-Kithrail-Activity", "1")
            .json(&message)
            .send()
            .await
            .context(UNAVAILABLE)?;
        ensure!(
            response.status() != StatusCode::NOT_FOUND,
            "Update the local Kithrail relay to read network activity."
        );
        ensure!(response.status() != StatusCode::SERVICE_UNAVAILABLE, BUSY);
        ensure!(response.status() == StatusCode::OK, UNAVAILABLE);
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await.context(UNAVAILABLE)? {
            ensure!(
                chunk.len() <= MAX_PAGE - data.len() && chunk.len() <= self.remaining,
                "Network history is too large for a dashboard refresh."
            );
            self.remaining -= chunk.len();
            data.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&data).context(INVALID)
    }
    async fn status(&mut self) -> Result<Status> {
        self.read(json!({"op":"status"})).await
    }
}

async fn fetch(port: u16, pairing: &ActivityPairing) -> Result<(Status, u64, Option<Totals>)> {
    let mut relay = Relay {
        client: Client::builder()
            .no_proxy()
            // Keep the source on the same interface as the pinned relay.
            // On a busy host explicit bind can still obtain a free port
            // when implicit loopback address selection fails.
            .local_address(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(1))
            .build()
            .context(UNAVAILABLE)?,
        port,
        remaining: MAX_TOTAL,
    };
    let head = relay.status().await?;
    let end = head.end()?;
    ensure!(
        head.chain_id == pairing.chain_id
            && pairing
                .network
                .as_deref()
                .is_none_or(|network| head.chain.strip_prefix("0x") == Some(network)),
        "This relay belongs to a different network than the paired wallet."
    );
    let epoch = (end - head.genesis_time) / HOUR;
    let (head, summary) =
        if epoch == 0 {
            (head, None)
        } else {
            let mut scan = Scan::new(&head, end);
            while let Some(first) = scan.next()? {
                let replies = relay.read(json!({
                "op":"blocks","chain":head.chain, "end":end, "first":first, "last":scan.height
            })).await?;
                scan.page(first, replies)?;
            }
            let mut after = relay.status().await?;
            ensure!(
                after.end()? == end
                    && after.chain == head.chain
                    && after.chain_id == head.chain_id
                    && after.registry_root == head.registry_root
                    && after.genesis_time == head.genesis_time
                    && after.clock_rate == head.clock_rate
                    && after.heartbeat_seconds == head.heartbeat_seconds
                    && after.height >= head.height
                    && after.timestamp >= head.timestamp
                    && (after.height != head.height || after.block_hash == head.block_hash),
                INVALID
            );
            // Report the most recent relay head, even when the completed
            // hour stayed the same. A single block cannot have two rates.
            if after.height == head.height && after.maintenance() != head.maintenance() {
                after.founder = json!({"invalid":true});
            }
            (after, Some(scan.totals))
        };
    Ok((head, end, summary))
}

impl Runtime {
    pub(crate) async fn network_activity(self: &Arc<Self>) -> Result<Value> {
        let pairing = self.activity_pairing()?;
        let _read = READ
            .try_acquire()
            .context("A network refresh is already running.")?;
        let (head, end, summary) =
            tokio::time::timeout(Duration::from_secs(10), fetch(8545, &pairing))
                .await
                .context("The local relay did not finish in time. Refresh to retry.")??;
        let rt = self.clone();
        tokio::task::spawn_blocking(move || {
            let projects = summary.as_ref().map(|s| rt.project_activity(&head,end,s)).transpose()?;
            ensure!(pairing == rt.activity_pairing()? && !rt.machine.lock().review_required(),
                "Wallet or device changed. Refresh the overview.");
            Ok(json!({
                "chain_id":head.chain_id, "chain":head.chain, "height":head.height, "clock_rate":head.clock_rate,
                "epoch":(end-head.genesis_time)/HOUR, "start":end.saturating_sub(HOUR).max(head.genesis_time), "end":end,
                "observed":kithrail_core::now(), "tip_time":head.timestamp, "counts":summary, "projects":projects,
                "maintenance":head.maintenance()
            }))
        }).await?
    }
}

#[cfg(test)]
mod tests;
