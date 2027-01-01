//! Optional, private authorization of a single objective's commissioning
//! roster. No farm package, account metadata, price or balance enters Core.
use super::*;

fn validate(request: &FarmRoster, brief: &ObjectiveBrief, at: u64) -> Result<()> {
    let id = |s: &str| valid_hash(s) && s.bytes().any(|b| b != b'0');
    ensure!(
        request.version == 1
            && id(&request.domain)
            && request.issued_at <= at
            && at < request.expires_at
            && request.expires_at - request.issued_at <= 86_400,
        "invalid private domain, roster version or authorization window"
    );
    let groups = brief.operators.values().collect::<BTreeSet<_>>();
    ensure!(
        &request.brief == brief
            && (4..=128).contains(&groups.len())
            && request.members.keys().eq(groups.iter().copied()),
        "review the exact current objective and every independent operator group"
    );
    let mut operators = BTreeSet::new();
    let mut agents = BTreeSet::new();
    for (group, seat) in &request.members {
        kithrail_identity::check_operator_key(&seat.operator)?;
        ensure!(
            id(group) && operators.insert(&seat.operator),
            "one unique farm operator per group required"
        );
        if let Some(agent) = &seat.agent {
            ensure!(
                id(agent) && agents.insert(agent),
                "invalid or repeated agent token"
            );
        }
    }
    Ok(())
}

impl Runtime {
    pub(crate) fn authorize_roster(
        &self,
        project: &str,
        objective: &str,
        request: FarmRoster,
        approve: Option<&str>,
    ) -> Result<Value> {
        let _serial = self.reward_gate.lock();
        let guard = self.db.preserve();
        let records = self.db.record_ids(project)?;
        let v = self.access(project)?;
        let charter = self.db.charter(project)?;
        let goal = v.objectives.get(objective).context("unknown objective")?;
        let device = self.db.identity();
        let brief = self.objective_brief(&v, &charter, goal)?;
        ensure!(
            brief.owner == device.id(),
            "the project owner must verify the private operator mapping"
        );
        let at = now();
        validate(&request, &brief, at)?;
        for member in brief.operators.keys() {
            let grant = charter.current().grant(member, at)?;
            ensure!(
                grant.expires == 0 || grant.expires >= request.expires_at,
                "the roster would outlive a membership"
            );
        }
        let fingerprint = digest(&(ROSTER_DOMAIN, &request));
        let slot = format!("operator-preview/v1/{}", digest(&(project, objective)));
        ensure!(
            records == self.db.record_ids(project)?
                && self.db.pending(project)? == 0
                && charter.head() == self.db.charter(project)?.head(),
            "the project changed while checking the roster"
        );
        drop(guard);
        if let Some(approval) = approve {
            let (expected, expires) = self
                .db
                .local::<(Id, u64)>(&slot)?
                .context("inspect this roster before signing")?;
            ensure!(
                valid_hash(approval)
                    && at < expires
                    && expected == digest(&(&fingerprint, approval)),
                "operator mapping changed or confirmation expired. Inspect again"
            );
            self.db.remove_local(&slot)?;
            let signed = device.sign(ROSTER_DOMAIN, request);
            ensure!(
                serde_json::to_vec(&signed)?.len() <= CONTRIBUTION_LIMIT,
                "roster too large"
            );
            Ok(serde_json::to_value(signed)?)
        } else {
            let approval = digest(&("private-roster-confirmation/v1", &fingerprint, id()));
            let expires = request.expires_at.min(at.saturating_add(600));
            self.db
                .set_local(&slot, &(digest(&(&fingerprint, &approval)), expires))?;
            Ok(
                json!({"request":request,"fingerprint":fingerprint,"approval":approval,
                "approve_before":expires,"payment_authorized":false,
                "review":"Verify the private farm domain, objective, policy, operators, token assignments and expiry. This cannot grant additional review authority or move funds."}),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;

    fn fixture() -> FarmRoster {
        let groups = (0..4).map(|i| digest(&("group", i))).collect::<Vec<_>>();
        let owner = Identity::generate().id();
        let mut operators = BTreeMap::new();
        let mut members = BTreeMap::new();
        for (i, g) in groups.into_iter().enumerate() {
            let device = if i == 0 {
                owner.clone()
            } else {
                Identity::generate().id()
            };
            operators.insert(device, g.clone());
            members.insert(
                g,
                FarmSeat {
                    operator: Identity::generate().id(),
                    agent: (i == 0).then(|| digest(&"token")),
                },
            );
        }
        FarmRoster {
            version: 1,
            domain: digest(&"network"),
            brief: ObjectiveBrief {
                owner,
                scope: digest(&"scope"),
                objective: digest(&"goal"),
                instruction: digest(&"task"),
                policy: digest(&"policy"),
                operators,
            },
            members,
            issued_at: 100,
            expires_at: 110,
        }
    }

    #[test]
    fn strict_current_roster_including_volunteers() {
        let good = fixture();
        validate(&good, &good.brief, 100).unwrap();
        assert!(validate(&good, &good.brief, 99).is_err());
        assert!(validate(&good, &good.brief, 110).is_err());
        let denied = |request: &FarmRoster| assert!(validate(request, &good.brief, 101).is_err());
        let mut edited = good.clone();
        edited.expires_at = 86501;
        denied(&edited);
        let mut edited = good.clone();
        edited.brief.policy = digest(&"later");
        denied(&edited);
        let mut edited = good.clone();
        edited.domain = "billing instruction".into();
        denied(&edited);
        let mut edited = good.clone();
        edited.members.pop_first();
        denied(&edited);
        let groups = good.members.keys().cloned().collect::<Vec<_>>();
        let mut edited = good.clone();
        edited.members.get_mut(&groups[0]).unwrap().operator = "0".repeat(64);
        denied(&edited);
        let mut edited = good.clone();
        edited.members.get_mut(&groups[0]).unwrap().operator =
            good.members[&groups[1]].operator.clone();
        denied(&edited);
        let mut edited = good.clone();
        for item in edited.members.values_mut() {
            item.agent = Some(digest(&"repeat"));
        }
        denied(&edited);
        let mut wire = serde_json::to_value(&good).unwrap();
        wire["members"][&groups[1]]
            .as_object_mut()
            .unwrap()
            .remove("agent");
        assert!(serde_json::from_value::<FarmRoster>(wire).is_err());
        let original = serde_json::to_string(&good).unwrap();
        let tag = format!("\"{}\":", groups[0]);
        let repeated = original.replace(
            &tag,
            &format!(
                "{tag}{},{tag}",
                serde_json::to_string(&good.members[&groups[0]]).unwrap()
            ),
        );
        assert!(serde_json::from_str::<FarmRoster>(&repeated).is_err());
    }
}
