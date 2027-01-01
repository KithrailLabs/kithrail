use super::*;
use kithrail_identity::Identity;
use tokio::time::timeout;

struct Pair {
    target: Arc<Runtime>,
    controller: Arc<Runtime>,
    p: Id,
    _root: tempfile::TempDir,
}
impl Pair {
    async fn new(shared: bool) -> Result<Self> {
        let root = tempfile::tempdir()?;
        let first = root.path().join("target");
        let second = root.path().join("controller");
        std::fs::create_dir(&first)?;
        std::fs::create_dir(&second)?;
        let owner = Store::open(first.join("db"), Identity::generate())?;
        let client = Store::open(second.join("db"), Identity::generate())?;
        let p = owner.create(crate::tests::project())?;
        let invitation = owner.invite(
            &p,
            Grant {
                device: client.identity().device(),
                role: Role::Executor,
                expires: 0,
                trusted: true,
            },
            600,
        )?;
        client.join(&owner.identity().id(), &invitation)?;
        let source = Peer::loopback(owner.clone(), 0).await?;
        let receiver = Peer::loopback(client.clone(), 0).await?;
        receiver.pair(&source.address(&p))?;
        let target = Runtime::new(owner.clone(), first, Some(source))?;
        let controller = Runtime::new(client.clone(), second, Some(receiver))?;
        owner.append(&p, Action::Pause { paused: true })?;
        let groups = || ReviewGroups::Independent {
            groups: if shared {
                vec![vec![owner.identity().id(), client.identity().id()]]
            } else {
                vec![vec![owner.identity().id()], vec![client.identity().id()]]
            },
            exclude: vec![],
        };
        let preview = target.review_groups(&p, Some(groups()), None)?;
        target.review_groups(
            &p,
            Some(groups()),
            preview["approval"].as_str().map(str::to_owned),
        )?;
        owner.append(&p, Action::Pause { paused: false })?;
        client.update(&p, &owner.charter(&p)?)?;
        client.ingest(&p, &owner.records(&p, &owner.record_ids(&p)?)?)?;
        let pair = Self {
            target,
            controller,
            p,
            _root: root,
        };
        pair.enable()?;
        Ok(pair)
    }

    fn enable(&self) -> Result<()> {
        let mut settings = self.target.settings();
        settings.contribution.enabled = true;
        self.target.configure(settings)
    }

    fn actor(&self) -> Id {
        self.controller.db.identity().id()
    }
    fn device(&self) -> Id {
        self.target.db.identity().id()
    }
    fn delegate(&self, allow_stop: bool, approve: Option<Id>) -> Result<Value> {
        self.target.local_supervision(SupervisionRequest::Grant {
            project: self.p.clone(),
            controller: self.actor(),
            minutes: 60,
            allow_stop,
            approve,
        })
    }
    fn grant(&self, allow_stop: bool) -> Result<Id> {
        let approval = self.delegate(allow_stop, None)?["approval"]
            .as_str()
            .unwrap()
            .to_owned();
        let result = self.delegate(allow_stop, Some(approval.clone()))?;
        assert!(self.delegate(allow_stop, Some(approval)).is_err());
        Ok(result["grant"]["id"].as_str().unwrap().to_owned())
    }
    fn revoke(&self, expected: Id) -> Result<Value> {
        self.target.local_supervision(SupervisionRequest::Revoke {
            project: self.p.clone(),
            controller: self.actor(),
            expected,
        })
    }
    async fn issue(&self, request: SupervisionRequest) -> Result<Value> {
        timeout(
            Duration::from_secs(5),
            self.controller.control(Control::Supervise { request }),
        )
        .await
        .context("local supervision timeout")?
    }
    async fn status(&self) -> Result<Value> {
        self.issue(SupervisionRequest::Inspect {
            project: self.p.clone(),
            device: self.device(),
        })
        .await
    }
    async fn stop(&self, approve: Option<Id>) -> Result<Value> {
        self.issue(SupervisionRequest::Stop {
            project: self.p.clone(),
            device: self.device(),
            approve,
        })
        .await
    }
    async fn preview(&self) -> Result<Id> {
        let receipt = self.stop(None).await?;
        assert!(self.target.settings().contribution.enabled);
        Ok(receipt["receipt"]["value"]["status"]["approval"]
            .as_str()
            .unwrap()
            .to_owned())
    }
    async fn close(self) -> Result<()> {
        self.controller.peer.as_ref().unwrap().close().await?;
        self.target.peer.as_ref().unwrap().close().await?;
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_signed_stop_is_separate_scoped_and_single_use() -> Result<()> {
    let pair = Pair::new(true).await?;
    assert!(pair.status().await.is_err());
    let inspect = pair.delegate(false, None)?;
    assert!(
        pair.delegate(true, inspect["approval"].as_str().map(str::to_owned))
            .is_err()
    );
    assert!(pair.status().await.is_err());
    let first = pair.grant(false)?;
    let health = pair.status().await?;
    let s = &health["receipt"]["value"]["status"];
    assert_eq!(s["can_stop"], false);
    assert_eq!(s["project_jobs"], 0);
    assert!(s["approval"].is_null());
    for word in [
        "wallet",
        "credentials",
        "token",
        "address",
        "settings",
        "hardware",
        "repository",
        "agent",
    ] {
        assert!(!health.to_string().contains(word));
    }
    assert!(pair.stop(None).await.is_err());
    assert!(pair.stop(Some(digest(&id()))).await.is_err());
    let last = pair.grant(true)?;
    assert!(pair.revoke(first).is_err());
    let stale = pair.preview().await?;
    let mut changed = pair.target.settings();
    changed.contribution.idle_seconds = 900;
    pair.target.configure(changed)?;
    assert!(pair.stop(Some(stale)).await.is_err());
    let approval = pair.preview().await?;
    let receipt = pair.stop(Some(approval.clone())).await?;
    assert_eq!(
        receipt["receipt"]["value"]["status"]["capacity"],
        "disabled"
    );
    assert!(!pair.target.settings().contribution.enabled);
    assert!(
        !pair
            .target
            .db
            .local::<Settings>("settings")?
            .unwrap()
            .contribution
            .enabled
    );
    pair.enable()?;
    assert!(pair.stop(Some(approval)).await.is_err());
    let unused = pair.preview().await?;
    pair.revoke(last)?;
    assert!(pair.stop(Some(unused)).await.is_err());
    assert!(pair.status().await.is_err());
    assert!(pair.target.settings().contribution.enabled);
    let record = pair.target.local_supervision(SupervisionRequest::List {})?;
    assert!(record["grants"].as_array().unwrap().is_empty());
    assert_eq!(record["history"][0]["event"], "revoked");
    assert_eq!(record["history"][1]["event"], "stopped");
    // Supervision is not project history. A normal sync still works.
    let a = pair.target.peer.as_ref().unwrap().address(&pair.p);
    pair.controller.sync_one(&a).await?;
    assert!(pair.controller.db.local::<Value>(ACCOUNT)?.is_none());
    pair.close().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn expired_and_membership_revoked_authorities_cannot_interrupt() -> Result<()> {
    let pair = Pair::new(true).await?;
    pair.grant(true)?;
    let challenge = pair.preview().await?;
    let mut book = Book::load(&pair.target.db)?;
    let grant = book.permits.values_mut().next().unwrap();
    grant.issued_at = now() - 121;
    grant.expires_at = now() - 1;
    pair.target.db.set_local(ACCOUNT, &book.permits)?;
    assert!(pair.stop(Some(challenge)).await.is_err());
    assert!(pair.status().await.is_err());
    let _ = pair.grant(true)?;
    let stale = pair.preview().await?;
    // Keep the caller partitioned from the policy update. The target must
    // still reject its old signed request on the authenticated transport.
    pair.target.db.revoke(&pair.p, &pair.actor())?;
    assert!(pair.stop(Some(stale)).await.is_err());
    assert!(pair.status().await.is_err());
    assert!(pair.target.settings().contribution.enabled);
    pair.close().await
}

#[tokio::test]
async fn an_unaffiliated_grant_is_not_remote_authority() -> Result<()> {
    let pair = Pair::new(false).await?;
    assert!(pair.delegate(true, None).is_err());
    assert!(pair.status().await.is_err());
    assert!(pair.target.settings().contribution.enabled);
    pair.close().await
}

#[test]
fn forbidden_intents_and_clock_replay_rejected() {
    let mut gate = Gate::default();
    let nonce = digest(&id());
    gate.admit("first", &nonce).unwrap();
    assert!(gate.admit("first", &nonce).is_err());
    for _ in 1..64 {
        gate.admit("first", &digest(&id())).unwrap();
    }
    assert!(gate.admit("first", &digest(&id())).is_err());
    // An overwhelmed or compromised controller cannot suppress another.
    gate.admit("second", &nonce).unwrap();
    for action in [
        "start", "restart", "resume", "run", "grant", "payment", "settings", "upgrade",
    ] {
        assert!(serde_json::from_value::<Intent>(json!({"action":action})).is_err());
    }
    assert!(serde_json::from_value::<Intent>(json!({"action":"inspect","wallet":true})).is_err());
    let (confirmation, token) = Confirmation::new("scope", 100, 40);
    assert!(confirmation.matches("scope", &token, 99));
    assert!(!confirmation.matches("scope", &token, 100));
    assert!(!confirmation.matches("other", &token, 60));
}
