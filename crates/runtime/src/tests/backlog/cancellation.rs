use super::*;
use futures_util::FutureExt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Exit {
    Unsent,
    Sent,
    LastUnsent,
    Output,
    Ambiguous,
    Timeout,
    Hung,
    LateReply,
}

struct Paused(Binding, Exit);

#[async_trait]
impl Provider for Paused {
    fn binding(&self) -> &Binding {
        &self.0
    }
    async fn generate(
        &self,
        prompt: &Prompt,
        token: &CancellationToken,
        stream: Stream,
    ) -> Result<Completion> {
        match self.1 {
            Exit::Sent | Exit::LastUnsent => stream(Update::Dispatched),
            Exit::Output => stream(Update::Text {
                delta: "partial".into(),
            }),
            _ => {}
        }
        token.cancelled().await;
        match self.1 {
            // A later subrequest's receipt cannot erase a prior dispatch
            // or any observed output, even if its dispatch signal was lost.
            Exit::Unsent | Exit::LastUnsent | Exit::Output => {
                unsent_preflight(&self.0, prompt, stream).await
            }
            Exit::Sent | Exit::Ambiguous => bail!("provider interrupted"),
            Exit::Timeout => Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into()),
            Exit::Hung => std::future::pending().await,
            Exit::LateReply => Ok(Completion {
                text: "{}".into(),
                input: 12,
                output: 2,
                millis: 1,
                peak_mib: 0,
            }),
        }
    }
}

#[tokio::test]
async fn cancellation_releases_only_proven_unsent_work_after_restart() -> Result<()> {
    for exit in [
        Exit::Unsent,
        Exit::Sent,
        Exit::LastUnsent,
        Exit::Output,
        Exit::Ambiguous,
        Exit::Timeout,
        Exit::Hung,
        Exit::LateReply,
    ] {
        let home = tempfile::tempdir()?;
        let who = Identity::generate();
        let open = || {
            Runtime::new(
                Store::open(home.path().join("data"), who.clone())?,
                home.path().into(),
                None,
            )
        };
        let rt = open()?;
        let (p, task, [first, sibling, _]) = author_fixture(&rt, None)?;
        let v = rt.db.view(&p)?;
        let prompt = prompts::draft(&json!({"task":v.tasks[&task].work}), 256, false);
        let job = Job {
            key: format!("{p}/work/{task}"),
            project: p.clone(),
            task: Some(task.clone()),
            agent: Some(workflow::identity(&who.id(), &first)),
            start: now(),
            spec: digest(&v.spec),
            epoch: v.epoch,
            op: Operation::Implement {
                attempt: id(),
                score: 1,
            },
            provider: Some(Arc::new(Paused(first, exit))),
            token: CancellationToken::new(),
        };
        let mut run =
            Box::pin(rt.run_claimed(&job, rt.generate(&job, &prompt, true), || unreachable!()));
        assert!(futures_util::poll!(run.as_mut()).is_pending());
        assert_eq!(rt.state.lock().inflight.len(), 1);
        job.token.cancel();
        assert!(
            run.as_mut()
                .now_or_never()
                .expect("stop must not wait for the adapter")
                .is_err()
        );
        drop(run);
        assert!(rt.state.lock().inflight.is_empty());
        assert!(rt.state.lock().retry.is_empty());
        drop(rt);

        let rt = open()?;
        rt.state.lock().health = volunteers::reading(600);
        let ledger = rt.db.allowance("shared")?;
        let held = exit != Exit::Unsent;
        assert_eq!(ledger.pending_work.len(), usize::from(held), "{exit:?}");
        assert_eq!(ledger.outstanding.len(), usize::from(held), "{exit:?}");
        assert_eq!((ledger.spent, ledger.billed_micros), (0, 0));
        let settings = rt.settings();
        let agent = workflow::identity(&who.id(), &sibling);
        let mut holds = workflow::ImplementationHolds::new(&rt.db, &settings, &who.id());
        assert_eq!(holds.held(&p, &task, &agent), held, "{exit:?}");
        assert!(!holds.held("another-project", &task, &agent));
        let replay = Job {
            agent: Some(agent),
            provider: Some(Arc::new(Scripted {
                binding: sibling,
                name: "Fixture Worker".into(),
            })),
            token: CancellationToken::new(),
            ..job
        };
        let result = rt.generate(&replay, &prompt, true).await;
        if held {
            assert!(result.is_err() && replay.token.is_cancelled(), "{exit:?}");
            assert_eq!(rt.db.allowance("shared")?, ledger);
        } else {
            result?;
            let done = rt.db.allowance("shared")?;
            assert_eq!((done.spent, done.billed_micros), (1, 0));
            assert!(done.pending_work.is_empty() && done.outstanding.is_empty());
        }
    }
    Ok(())
}
