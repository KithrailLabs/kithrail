//! One anonymous GitHub issue reader per publisher profile. Reserve each
//! GET before I/O. A dropped request cannot refund itself on restart. The
//! provider's own headers may further reduce capacity shared by this IP.
use super::*;
use reqwest::{StatusCode, header::HeaderMap};
const KEY: &str = "github-intake-window/v1";
const MAX: usize = 60;
const HOUR: u64 = 3600;
pub(super) const CHECK: usize = 2; // one issue page plus a fresh identity read

#[derive(Serialize, Deserialize, Default)]
struct Window {
    sent: Vec<u64>,
    upstream: Option<(usize, u64)>,
    limited: u8,
}

#[derive(Serialize)]
pub(super) struct Capacity {
    pub available: usize,
    pub retry_at: u64,
}

impl Window {
    fn read(db: &Store, at: u64) -> Result<Self> {
        let mut w = db.local::<Self>(KEY)?.unwrap_or_default();
        ensure!(w.sent.len() <= MAX, "invalid public issue request history");
        w.sent.retain(|stamp| stamp.saturating_add(HOUR) > at);
        w.sent.sort_unstable();
        w.upstream = w.upstream.filter(|(_, reset)| *reset > at);
        Ok(w)
    }
    fn capacity(&self, calls: usize, at: u64, retry: u64) -> Capacity {
        let mut available = MAX - self.sent.len();
        let mut retry_at = if retry > at { retry } else { 0 };
        if let Some((remaining, reset)) = self.upstream {
            available = available.min(remaining);
            if remaining < calls {
                retry_at = retry_at.max(reset);
            }
        }
        let extra = calls.saturating_sub(MAX - self.sent.len());
        if extra > 0 {
            retry_at = retry_at.max(self.sent[extra - 1].saturating_add(HOUR));
        }
        Capacity {
            available: if retry > at { 0 } else { available },
            retry_at,
        }
    }
    fn observe(&mut self, headers: &HeaderMap, status: StatusCode, at: u64) -> u64 {
        let number = |key: &str| headers.get(key)?.to_str().ok()?.parse::<u64>().ok();
        let remaining = number("x-ratelimit-remaining");
        let reset = number("x-ratelimit-reset").filter(|r| *r > at);
        if let Some(left) = remaining {
            let current = left.min(MAX as u64) as usize;
            let end = reset.unwrap_or_else(|| at.saturating_add(HOUR));
            self.upstream = Some(match self.upstream {
                Some((known, until)) if until > at => (current.min(known), until.max(end)),
                _ => (current, end),
            });
        }
        let exhausted = remaining == Some(0);
        let limited = matches!(
            status,
            StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS
        );
        self.limited = if limited {
            self.limited.saturating_add(1)
        } else {
            0
        };
        if exhausted || limited || number("retry-after").is_some() {
            let wait = 60u64
                .saturating_mul(1u64 << self.limited.saturating_sub(1).min(6))
                .min(HOUR);
            at.saturating_add(number("retry-after").unwrap_or_default().max(wait))
                .max(if exhausted { reset.unwrap_or(0) } else { 0 })
        } else {
            0
        }
    }
}

pub(super) fn capacity(db: &Store, calls: usize, at: u64) -> Result<Capacity> {
    ensure!((1..=MAX).contains(&calls), "invalid issue request count");
    let prior = db.local::<u64>(github::RETRY)?.unwrap_or_default();
    Ok(Window::read(db, at)?.capacity(calls, at, prior))
}

pub(super) fn check(db: &Store, calls: usize) -> Result<()> {
    ensure!(
        capacity(db, calls, now())?.retry_at == 0,
        "public issue checks are waiting for the GitHub allowance. Check Continuous work for the next retry"
    );
    Ok(())
}

// All production callers hold Runtime::intake_lock for the full exchange.
// A preview can require three calls. Each one rechecks the preceding headers.
pub(super) fn reserve(db: &Store, at: u64) -> Result<()> {
    let mut window = Window::read(db, at)?;
    let retry = db.local::<u64>(github::RETRY)?.unwrap_or_default();
    ensure!(
        window.capacity(1, at, retry).retry_at == 0,
        "GitHub requested a delay before the next issue check"
    );
    window.sent.push(at);
    if let Some((remaining, _)) = &mut window.upstream {
        *remaining = remaining.saturating_sub(1);
    }
    db.set_local(KEY, &window)
}

pub(super) fn observe(db: &Store, headers: &HeaderMap, status: StatusCode, at: u64) -> Result<()> {
    let mut window = Window::read(db, at)?;
    let retry = window.observe(headers, status, at);
    if retry > at {
        let retry = retry.max(db.local::<u64>(github::RETRY)?.unwrap_or_default());
        db.set_local_batch(&[(KEY, json!(window)), (github::RETRY, json!(retry))])
    } else {
        db.set_local(KEY, &window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;

    #[test]
    fn uncertain_requests_and_ip_pressure_survive_restarts() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let id = Identity::generate();
        let open = || Store::open(temp.path().join("db"), id.clone());
        let db = open()?;
        for i in 0..59 {
            reserve(&db, 10_000 + i)?;
        }
        let page = capacity(&db, CHECK, 10_100)?;
        assert_eq!((page.available, page.retry_at), (1, 13_600));
        reserve(&db, 10_100)?;
        assert!(reserve(&db, 10_101).is_err());
        drop(db);
        let db = open()?;
        assert_eq!(capacity(&db, CHECK, 10_102)?.retry_at, 13_601);
        assert_eq!(capacity(&db, CHECK, 9999)?.available, 0);
        assert_eq!(capacity(&db, CHECK, 13_601)?.available, 2);
        assert_eq!(capacity(&db, CHECK, 13_601)?.retry_at, 0);
        let mut h = HeaderMap::new();
        h.insert("x-ratelimit-remaining", "2".parse()?);
        h.insert("x-ratelimit-reset", "18000".parse()?);
        observe(&db, &h, StatusCode::OK, 14_000)?;
        reserve(&db, 14_000)?;
        assert_eq!(capacity(&db, CHECK, 14_000)?.retry_at, 18_000);
        assert_eq!(capacity(&db, 1, 14_000)?.retry_at, 0);
        reserve(&db, 14_000)?;
        assert!(reserve(&db, 14_001).is_err());
        assert_eq!(capacity(&db, CHECK, 18_000)?.available, MAX);
        Ok(())
    }

    #[test]
    fn repeated_secondary_limits_back_off_without_ignoring_provider_deadlines() -> Result<()> {
        let mut w = Window::default();
        let mut h = HeaderMap::new();
        assert_eq!(w.observe(&h, StatusCode::TOO_MANY_REQUESTS, 1000), 1060);
        assert_eq!(w.observe(&h, StatusCode::FORBIDDEN, 1060), 1180);
        assert_eq!(w.observe(&h, StatusCode::OK, 1180), 0);
        h.insert("retry-after", "3600".parse()?);
        assert_eq!(w.observe(&h, StatusCode::TOO_MANY_REQUESTS, 1200), 4800);
        h.insert("x-ratelimit-remaining", "0".parse()?);
        h.insert("x-ratelimit-reset", "9000".parse()?);
        assert_eq!(w.observe(&h, StatusCode::OK, 1500), 9000);
        assert_eq!(w.capacity(CHECK, 1500, 0).retry_at, 9000);
        Ok(())
    }
}
