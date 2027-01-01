//! The origin device must inspect and approve all terms before starting a
//! fresh run. Recheck the lifetime, assigned operator, model and license
//! policy, objective, operator roster and enrollment at every boundary.
use super::*;

fn skill(key: &TrialKey) -> Result<Skill> {
    probes::ALL
        .into_iter()
        .find(|s| s.name() == key.skill)
        .context("unsupported benchmark skill")
}

impl BenchmarkRequest {
    fn check(&self, pin: &Pin, at: u64) -> Result<()> {
        pin.check()?;
        skill(&self.key)?;
        ensure!(
            self.version == 1
                && valid_hash(&self.challenge)
                && self.challenge.bytes().any(|c| c != b'0')
                && self.authorized_at <= at
                && at < self.expires_at
                && self.expires_at - self.authorized_at <= WINDOW
                && self.key.suite == probes::suite()
                && self.key.weights == pin.sha256
                && self.key.manifest == pin.manifest_sha256
                && (1..=16).contains(&self.licenses.len())
                && self.licenses.iter().all(|l| l == &pin.license),
            "expired or incompatible study, pinned model, licenses or case suite"
        );
        Ok(())
    }
}

impl Runtime {
    fn consent(
        &self,
        project: &str,
        objective: &str,
        request: &BenchmarkRequest,
        pin: &Pin,
        mode: BenchmarkMode,
    ) -> Result<Consent> {
        let at = now();
        request.check(pin, at)?;
        let v = self.access(project)?;
        let charter = self.db.charter(project)?;
        let obj = v
            .objectives
            .get(objective)
            .context("unknown benchmark objective")?;
        let brief = self.objective_brief(&v, &charter, obj)?;
        let s = self.settings();
        self.trial_access(&v, &s)?;
        let mut grants = grants(&self.db)?;
        let g = grants
            .remove(project)
            .context("approve project model trials first")?;
        g.policy.check()?;
        let (publisher, _) = pin
            .repository
            .split_once('/')
            .context("invalid publisher")?;
        allowed(&v, &s).require(pin.license, "study")?;
        let membership = charter
            .current()
            .execution_grant(&self.db.identity().id(), at)?;
        ensure!(
            !v.paused
                && membership.trusted
                && (membership.expires == 0 || membership.expires >= request.expires_at)
                && g.policy.share_reports
                && g.scope == grant_scope(&v, &s, &g.policy)
                && g.policy.publishers.contains(publisher)
                && pin.bytes <= u64::from(g.policy.max_file_mib) * MIB,
            "review trial sharing permissions, publisher, membership and size limits"
        );
        let enrollment = match mode {
            BenchmarkMode::Volunteer => None,
            BenchmarkMode::Reward => Some(self.benchmark_registration(project, &brief.scope)?),
        };
        Ok(Consent {
            project: project.to_owned(),
            objective: objective.to_owned(),
            brief,
            mode,
            request: request.clone(),
            pin: pin.clone(),
            grant: revision(&v, &s, Some(&g)),
            enrollment,
        })
    }

    pub(super) fn current_study(&self, project: &str, challenge: &str) -> Result<Record> {
        let record = load(&self.db, project)?.context("no approved study")?;
        let c = &record.consent;
        ensure!(
            c.request.challenge == challenge
                && c.project == project
                && c.request.authorized_at <= record.approved_at
                && record.approved_at <= now()
                && *c == self.consent(project, &c.objective, &c.request, &c.pin, c.mode)?,
            "the authorized benchmark or its account changed"
        );
        Ok(record)
    }

    fn approve_study(&self, c: Consent, approve: Option<Id>) -> Result<Value> {
        let at = now();
        let key = preview(&c.project);
        let max_download = self.study_bytes(&c)?;
        let fingerprint = digest(&("private-model-study/v1", &c, max_download));
        let live = load(&self.db, &c.project)?;
        ensure!(
            live.as_ref()
                .is_none_or(|r| r.consent.request.expires_at <= at),
            "finish exporting and cancel the existing study first"
        );
        let mut seen = self.db.local::<Map<u64>>(SEEN)?.unwrap_or_default();
        seen.retain(|_, expires| *expires > at);
        ensure!(
            seen.len() < 128 && !seen.contains_key(&c.request.challenge),
            "study already approved or one-hour approval limit reached"
        );
        if let Some(approval) = approve {
            let (expected, expires) = self
                .db
                .local::<Option<(Id, u64)>>(&key)?
                .flatten()
                .context("inspect the exact request first")?;
            ensure!(
                at < expires
                    && valid_hash(&approval)
                    && expected == digest(&(&fingerprint, &approval)),
                "study changed or approval expired"
            );
            seen.insert(c.request.challenge.clone(), c.request.expires_at);
            let record = Record {
                consent: c,
                approved_at: at,
                max_download,
                result: None,
            };
            self.db.set_local_batch(&[
                (&key, Value::Null),
                (&slot(&record.consent.project), json!(record)),
                (SEEN, json!(seen)),
            ])?;
            self.bump("");
            Ok(record.summary())
        } else {
            let approval = digest(&("study-preview/v1", &fingerprint, id()));
            let expires = c.request.expires_at.min(at.saturating_add(600));
            self.db
                .set_local(&key, &(digest(&(&fingerprint, &approval)), expires))?;
            Ok(
                json!({"fingerprint":fingerprint,"approval":approval,"approve_before":expires,
                "project":c.project,"objective":c.objective,"brief":c.brief,"mode":c.mode,
                "request":c.request,"pin":c.pin,"grant":c.grant,"max_download":max_download,
                "payment_authorized":false,
                "review":"Verify the target, license chain, operator roster, request and expiry. Approving can use the local CPU and trial download allowance. The project receives the complete comparison including failures and public model citations. Export to farming requires a separate acknowledgment."}),
            )
        }
    }

    pub(crate) fn benchmark(&self, action: BenchmarkAction) -> Result<Value> {
        let _serial = self.reward_gate.lock();
        match action {
            BenchmarkAction::Authorize {
                project,
                objective,
                request,
                pin,
                mode,
                approve,
            } => {
                let consent = self.consent(&project, &objective, &request, &pin, mode)?;
                self.approve_study(consent, approve)
            }
            BenchmarkAction::Targets { project } => {
                let v = self.access(&project)?;
                let matrix = self.comparisons(&v)?;
                ensure!(!matrix.truncated, "incomplete benchmark inventory");
                let mut targets = Vec::new();
                for (key, seats) in &matrix.rows {
                    let Some((_, report)) = seats
                        .values()
                        .find(|(id, r)| v.trials.contains_key(id) && r.conditions.is_some())
                    else {
                        continue;
                    };
                    let c = report.conditions.as_ref().context("legacy comparison")?;
                    let licenses = c.licenses.iter().map(|entry| entry.2).collect::<Vec<_>>();
                    targets.push(
                        json!({"id":key.id(),"key":key,"pin":report.pin,"licenses":licenses,
                        "held":matrix.excluded(key)}),
                    );
                }
                Ok(json!({"suite":probes::suite(),"targets":targets}))
            }
            BenchmarkAction::Status { project } => {
                let Some(r) = load(&self.db, &project)? else {
                    return Ok(json!({"state":"none"}));
                };
                let mut status = r.summary();
                let state = if let Err(reason) =
                    self.current_study(&project, &r.consent.request.challenge)
                {
                    status["reason"] = json!(reason.to_string());
                    "blocked"
                } else if let Some(result) = &r.result {
                    if self
                        .study_report(&self.access(&project)?, &r.consent, result)
                        .is_ok()
                    {
                        "ready"
                    } else {
                        "withdrawn_or_superseded"
                    }
                } else {
                    let history: History = self.db.local(&ledger(&project))?.unwrap_or_default();
                    let state = self.state.lock();
                    let active = state.trial_active()
                        && state
                            .installation
                            .as_ref()
                            .is_some_and(|install| install.project == project)
                        && history.last_study.as_ref() == Some(&r.consent.request.challenge);
                    if active {
                        "running"
                    } else if history.study_transfer.as_ref() == Some(&r.consent.request.challenge)
                    {
                        status["reason"] = json!(
                            "The prior transfer remains charged. Cancel this request and review a new one before downloading again."
                        );
                        "interrupted"
                    } else {
                        let problem = state.trial_hold().or_else(|| {
                            (!state.focus.policy.projects.includes(&project))
                                .then_some("Project outside current focus")
                        });
                        status["reason"] = json!(problem);
                        if history.last_study.as_ref() == Some(&r.consent.request.challenge) {
                            status["last_result"] = json!(history.message);
                            status["retry_after"] = json!(history.next_check);
                        }
                        "waiting"
                    }
                };
                status["state"] = json!(state);
                Ok(status)
            }
            BenchmarkAction::Cancel { project, challenge } => {
                let r = load(&self.db, &project)?.context("no approved study")?;
                ensure!(r.consent.request.challenge == challenge, "study changed");
                self.db.remove_local(&slot(&project))?;
                // The running comparison checks its exact authorization every second.
                self.bump("");
                Ok(json!({"cancelled":true,"history_preserved":true}))
            }
            BenchmarkAction::Export {
                project,
                challenge,
                acknowledge_private,
            } => {
                ensure!(
                    acknowledge_private,
                    "acknowledge disclosing the operator roster and model conditions"
                );
                self.export_study(&project, &challenge)
            }
        }
    }
}

pub(in crate::trials) fn update_grants(db: &Store, project: &str, all: &Map<Grant>) -> Result<()> {
    db.set_local_batch(&[
        (GRANTS, json!(all)),
        (&slot(project), Value::Null),
        (&preview(project), Value::Null),
    ])
}

impl Runtime {
    pub(in crate::trials) fn study_job(&self, v: &View, s: &Settings) -> Result<Option<Job>> {
        let Some(pending) = load(&self.db, &v.project)?.filter(Record::pending) else {
            return Ok(None);
        };
        let challenge = &pending.consent.request.challenge;
        let _serial = self.reward_gate.lock();
        let live = self.current_study(&v.project, challenge)?;
        ensure!(live.pending(), "study already measured");
        let c = live.consent;
        let skill = skill(&c.request.key)?;
        let mut incumbent = 0;
        for binding in s.bindings.values().filter(|b| workflow::permitted(s, v, b)) {
            let Endpoint::Local { worker } = &binding.endpoint else {
                continue;
            };
            let m = worker.model_spec()?;
            if m.sha256 != c.pin.sha256
                && let Some(scores) = self.db.local::<Scores>(&probes::key(&m.sha256))?
                && let Some(score) = scores.get(&skill)
            {
                incumbent = incumbent.max(score.correct);
            }
        }
        Ok(Some(Job {
            pin: c.pin,
            skill,
            incumbent,
            challenge: challenge.to_owned(),
            max_download: live.max_download,
        }))
    }

    pub(in crate::trials) fn study_live(&self, project: &str, challenge: &str) -> Result<()> {
        let _serial = self.reward_gate.lock();
        ensure!(
            self.current_study(project, challenge)?.pending(),
            "study already measured"
        );
        Ok(())
    }

    pub(in crate::trials) fn study_provenance(
        &self,
        project: &str,
        job: &Job,
        proof: &Proof,
    ) -> Result<()> {
        let _serial = self.reward_gate.lock();
        let record = self.current_study(project, &job.challenge)?;
        let c = &record.consent;
        let at = now();
        ensure!(
            record.pending()
                && record.approved_at <= at
                && c.request.key.skill == job.skill.name()
                && c.pin == job.pin
                && proof.pin()? == c.pin
                && c.request
                    .licenses
                    .iter()
                    .copied()
                    .eq(proof.chain.iter().map(|e| e.license)),
            "benchmark target or license history changed"
        );
        Ok(())
    }

    pub(in crate::trials) fn start_study(
        &self,
        project: &str,
        job: &Job,
        proof: &Proof,
    ) -> Result<Started> {
        self.study_provenance(project, job, proof)?;
        let me = self.db.identity().id();
        let prior = self
            .access(project)?
            .trials
            .into_iter()
            .filter(|(_, t)| t.reporter == me && t.stamp.key.weights == job.pin.sha256)
            .map(|(object, _)| object)
            .collect();
        Ok(Started {
            challenge: job.challenge.clone(),
            project: project.to_owned(),
            at: now(),
            prior,
        })
    }

    pub(in crate::trials) fn finish_study(&self, started: Started, object: Id) -> Result<()> {
        let _serial = self.reward_gate.lock();
        let project = &started.project;
        let mut record = self.current_study(project, &started.challenge)?;
        ensure!(
            record.pending()
                && started.at >= record.approved_at
                && !started.prior.contains(&object),
            "study expired or already measured"
        );
        let result = ResultRef {
            started_at: started.at,
            object,
            issued_at: None,
        };
        self.study_report(&self.access(project)?, &record.consent, &result)?;
        record.result = Some(result);
        self.db.set_local(&slot(project), &record)
    }
}
