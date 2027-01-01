//! Exercise the HTTP client with a loopback-only sequence of GitHub responses.
//! No credentials, keychain, repositories or network outside localhost.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use kithrail_project::Change;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};

struct Call {
    route: String,
    body: Option<Value>,
    status: u16,
    response: Value,
}

async fn fixture_listener() -> std::io::Result<TcpListener> {
    // An available port on one loopback family does not imply one on the other.
    let addresses = [
        SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        SocketAddr::from((Ipv6Addr::LOCALHOST, 0)),
    ];
    TcpListener::bind(addresses.as_slice()).await
}

fn fixture_client(listener: &TcpListener) -> Result<Transport> {
    let address = listener.local_addr()?;
    ensure!(address.ip().is_loopback());
    Ok(Transport {
        http: Client::builder()
            .local_address(address.ip())
            .timeout(Duration::from_secs(5))
            .no_proxy()
            .build()?,
        fixture: Some(address),
    })
}

fn get(path: &str, response: Value) -> Call {
    Call {
        route: format!("GET /repos/fixture/app{path}"),
        body: None,
        status: 200,
        response,
    }
}
fn post(path: &str, body: Value, response: Value) -> Call {
    Call {
        route: format!("POST /repos/fixture/app{path}"),
        body: Some(body),
        status: 201,
        response,
    }
}

async fn serve(listener: TcpListener, steps: Vec<Call>) -> Result<()> {
    for (i, call) in steps.into_iter().enumerate() {
        let (stream, peer) =
            tokio::time::timeout(Duration::from_secs(10), listener.accept()).await??;
        ensure!(peer.ip().is_loopback(), "nonlocal connection");
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await?;
        assert_eq!(line.trim(), format!("{} HTTP/1.1", call.route));
        let mut headers = Map::new();
        loop {
            line.clear();
            ensure!(reader.read_line(&mut line).await? > 0, "missing headers");
            if line.trim().is_empty() {
                break;
            }
            let (name, value) = line.split_once(':').unwrap();
            headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
        }
        assert_eq!(
            headers["authorization"],
            if i == 0 {
                "Bearer fixture-jwt"
            } else {
                "Bearer fixture-installation"
            }
        );
        assert_eq!(headers["x-github-api-version"], "2026-03-10");
        let size = headers
            .get("content-length")
            .map_or(0, |s| s.parse::<usize>().unwrap());
        ensure!(size < 65536, "unexpected fixture size");
        let mut bytes = vec![0; size];
        reader.read_exact(&mut bytes).await?;
        let actual = if size == 0 {
            None
        } else {
            Some(serde_json::from_slice::<Value>(&bytes)?)
        };
        assert_eq!(actual, call.body, "{}", call.route);
        let content = call.response.to_string();
        let status = match call.status {
            200 => "200 OK",
            201 => "201 Created",
            404 => "404 Not Found",
            _ => bail!("unknown response"),
        };
        let reply = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{content}",
            content.len()
        );
        reader.get_mut().write_all(reply.as_bytes()).await?;
        reader.get_mut().shutdown().await?;
    }
    Ok(())
}

#[tokio::test]
async fn github_checks_identity_branch_and_receipts_over_http() -> Result<()> {
    let repo = Repository {
        name: "demo".into(),
        branch: "stable".into(),
        remote: "fixture/app".into(),
        revision: "1".repeat(40),
        inputs: vec!["src".into()],
        writable: vec!["src".into()],
        excluded: vec![],
        generated: vec![],
    };
    let rules = Protection {
        repository_id: 321,
        visibility: Visibility::Public,
        remote: repo.remote.clone(),
        branch: repo.branch.clone(),
        checks: Map::from([("rail".into(), 871)]),
    };
    let enrollment = Enrollment {
        app_id: 11,
        installation_id: 29,
        repositories: Map::from([(repo.name.clone(), rules)]),
        project: "project".into(),
        node: "node".into(),
        expires: now() + 300,
    };
    let (base, head, merge) = (&repo.revision, "2".repeat(40), "3".repeat(40));
    let original = kithrail_project::git_tree_hash([])?;
    let data = STANDARD.encode(b"Birch\n");
    let blob = kithrail_project::blob_hash(b"Birch\n");
    let src = kithrail_project::git_tree_hash([("sign", "100644", blob.as_str())])?;
    let changed = kithrail_project::git_tree_hash([("src", "040000", src.as_str())])?;
    let read_base = || {
        [
            get(
                &format!("/git/commits/{base}"),
                json!({"sha":base,"tree":{"sha":original}}),
            ),
            get(
                &format!("/git/trees/{original}"),
                json!({"sha":original,"tree":[],"truncated":false}),
            ),
        ]
    };
    let commit = json!({"sha":head,"tree":{"sha":changed},"parents":[{"sha":base}]});
    let changes = ChangeSet {
        version: 1,
        task: "sign".into(),
        spec: "6".repeat(64),
        bases: Map::from([(repo.name.clone(), base.clone())]),
        summary: "Change the sign to Birch".into(),
        changes: vec![Change {
            repo: repo.name.clone(),
            path: "src/sign".into(),
            before: None,
            executable: false,
            data: Some(data.clone()),
            producer: None,
        }],
    };
    let c = Candidate {
        rebased_from: None,
        measurement: None,
        id: "7".repeat(64),
        attempt: "a".into(),
        task: changes.task.clone(),
        round: 0,
        spec: changes.spec.clone(),
        epoch: 1,
        artifact: digest(&changes),
        changes: changes.repositories(),
        authors: Default::default(),
        risk: Risk::Routine,
        created: now(),
        checks: vec![Finding {
            failure: None,
            check: "sign".into(),
            proof: "8".repeat(64),
            passed: true,
        }],
        validator: Some("model".into()),
        weights: Map::new(),
        reviews: Map::new(),
        visual: None,
        permit: false,
        staged: Map::new(),
        receipts: vec![],
        adopted: vec![],
        published: false,
        reopened: false,
        invalidated_by: None,
        repeated_ci: None,
        confirmed_correction: None,
    };
    let mut invalid = c.clone();
    invalid.checks[0].proof = "unreviewed text".into();
    assert!(pull_body(&invalid).is_err());
    let branch = format!("kithrail/{}", c.id);
    let protection_path = "/branches/stable/protection";
    let protected = json!({"required_status_checks":{"contexts":["rail"]},"enforce_admins":{"enabled":true},
        "allow_force_pushes":{"enabled":false},"allow_deletions":{"enabled":false}});
    let required = json!({"strict":true,"checks":[{"context":"rail","app_id":871}]});
    let repository = |private: bool| {
        let visibility = if private { "private" } else { "public" };
        get(
            "",
            json!({"id":321, "full_name":"fixture/app", "archived":false, "disabled":false,
                       "allow_merge_commit":true, "private":private, "visibility":visibility}),
        )
    };
    let prerequisites = || {
        vec![
            repository(false),
            get(protection_path, protected.clone()),
            get(
                &format!("{protection_path}/required_status_checks"),
                required.clone(),
            ),
            get("/git/ref/heads/stable", json!({"object":{"sha":base}})),
        ]
    };
    let pr = json!({"number":9,"state":"open","draft":false,"merged":false,"mergeable":true,"mergeable_state":"clean",
        "head":{"ref":branch,"sha":head,"repo":{"id":321}},"base":{"ref":"stable","sha":base,"repo":{"id":321}}});
    let mut read_steps = vec![Call {
        route: "POST /app/installations/29/access_tokens".into(),
        status: 201,
        response: test_token("read"),
        body: Some(
            json!({"repository_ids":[321],"permissions":{"contents":"read","pull_requests":"read",
            "checks":"read","administration":"read","statuses":"read"}}),
        ),
    }];
    read_steps.extend(prerequisites());
    let listener = fixture_listener().await?;
    let client = fixture_client(&listener)?;
    let mock = tokio::spawn(serve(listener, read_steps));
    let reader = GitHub::issue(
        &enrollment,
        client,
        Zeroizing::new("fixture-jwt".to_string()),
        true,
    )
    .await?;
    reader.verify_base(&repo).await?;
    assert!(
        reader
            .create(&repo, "/pulls", json!({}))
            .await
            .unwrap_err()
            .to_string()
            .contains("cannot modify")
    );
    mock.await??;

    let mut steps = vec![Call {
        route: "POST /app/installations/29/access_tokens".into(),
        status: 201,
        response: test_token("write"),
        body: Some(
            json!({"repository_ids":[321],"permissions":{"contents":"write","pull_requests":"write",
            "checks":"read","administration":"read","statuses":"read"}}),
        ),
    }];
    // The ID, owner, branch and base stay fixed. The visibility changes after
    // reading the tree, just before sending a blob. Expect no POST at all.
    let mut private = prerequisites();
    private[0] = repository(true);
    steps.extend(private);
    steps.extend(read_base());
    steps.push(repository(false));
    steps.extend(prerequisites());
    steps.extend(read_base());
    steps.extend([
        repository(false),
        post("/git/blobs",json!({"encoding":"base64","content":data}),json!({"sha":blob})),
        repository(false),
        post("/git/trees",json!({"base_tree":original,"tree":[{"path":"src/sign","mode":"100644","type":"blob","sha":blob}]}),json!({"sha":changed})),
        Call{status:404,..get(&format!("/git/ref/heads/{branch}"),Value::Null)},
        repository(false),
        post("/git/commits",json!({"message":format!("Kithrail candidate {}",c.id),"tree":changed,"parents":[base]}),commit.clone()),
        repository(false),
        post("/git/refs",json!({"ref":format!("refs/heads/{branch}"),"sha":head}),json!({})),
        get(&format!("/pulls?state=all&head=fixture:{branch}&base=stable"),json!([])),
        repository(false),
        post("/pulls",json!({"title":format!("Kithrail • verified change {}",&c.id[..12]),"base":"stable","head":branch,
            "maintainer_can_modify":false,"body":format!("Candidate `{}`\n\nApproved artifact `{}`\n\nValidation receipts\n\n* `{}`",c.id,c.artifact,c.checks[0].proof)}),pr.clone()),
    ]);
    // A resumed operation must rediscover the complete expected tree.
    steps.extend(read_base());
    steps.push(get(&format!("/git/commits/{head}"), commit.clone()));
    let mut different = commit;
    different["tree"]["sha"] = json!("4".repeat(40));
    steps.extend(read_base());
    steps.push(get(&format!("/git/commits/{head}"), different));
    // Stale pair, rules drift, wrong producer, failed CI, then a clean result.
    let mut moved = pr.clone();
    moved["head"]["sha"] = json!("a".repeat(40));
    steps.push(get("/pulls/9", moved));
    let mut drift = prerequisites();
    drift.truncate(3);
    drift[2].response["checks"][0]["app_id"] = json!(872);
    steps.push(get("/pulls/9", pr.clone()));
    steps.extend(drift);
    for (id, result) in [(872, "success"), (871, "failure"), (871, "success")] {
        steps.push(get("/pulls/9", pr.clone()));
        steps.extend(prerequisites());
        steps.push(get(&format!("/commits/{head}/check-runs?filter=latest&per_page=100"),json!({
            "total_count":1,"check_runs":[{"id":8244,"name":"rail","app":{"id":id},"status":"completed","conclusion":result,"head_sha":head}]
        })));
    }
    // A visibility change after CI also prevents the final write.
    steps.push(repository(true));
    steps.push(repository(false));
    steps.push(Call{route:"PUT /repos/fixture/app/pulls/9/merge".into(),status:200,
        body:Some(json!({"sha":head,"merge_method":"merge","commit_title":format!("Merge verified Kithrail candidate {}",c.id)})),
        response:json!({"sha":merge,"merged":true})});
    let receipts = || {
        [
            get(
                &format!("/git/commits/{merge}"),
                json!({"sha":merge,"tree":{"sha":changed},"parents":[{"sha":base},{"sha":head}]}),
            ),
            get(
                &format!("/git/commits/{head}"),
                json!({"sha":head,"tree":{"sha":changed},"parents":[{"sha":base}]}),
            ),
        ]
    };
    steps.extend(receipts());
    let mut completed = pr.clone();
    completed["merged"] = json!(true);
    completed["merge_commit_sha"] = json!(merge);
    completed["state"] = json!("closed");
    steps.push(get("/pulls/9", completed.clone()));
    steps.extend(receipts());
    let listener = fixture_listener().await?;
    let client = fixture_client(&listener)?;
    let mock = tokio::spawn(serve(listener, steps));
    let mut gh = GitHub::issue(
        &enrollment,
        client,
        Zeroizing::new("fixture-jwt".to_string()),
        false,
    )
    .await?;
    gh.enrollment
        .repositories
        .get_mut("demo")
        .unwrap()
        .visibility = Visibility::Private;
    let mut origin = Issue {
        remote: repo.remote.clone(),
        repository_id: "321".into(),
        issue_id: "5000".into(),
        number: 42,
        labelled: true,
        collaborator: false,
    };
    gh.source = Some((c.id.clone(), origin.clone()));
    assert_eq!(gh.description(&repo, &c)?, pull_body(&c)?);
    assert!(
        gh.stage(&repo, &c, &changes)
            .await
            .unwrap_err()
            .to_string()
            .contains("visibility")
    );
    gh.enrollment
        .repositories
        .get_mut("demo")
        .unwrap()
        .visibility = Visibility::Public;
    assert_eq!(
        gh.description(&repo, &c)?,
        format!("{}\n\nRefs #42", pull_body(&c)?)
    );
    origin.repository_id = "999".into();
    gh.source = Some((c.id.clone(), origin));
    assert_eq!(gh.description(&repo, &c)?, pull_body(&c)?);
    gh.source = None;
    let stage = gh.stage(&repo, &c, &changes).await?;
    assert_eq!(stage.head, head);
    assert_eq!(stage.pr, 9);
    gh.verify_staged(&repo, &stage, &changes).await?;
    assert!(gh.verify_staged(&repo, &stage, &changes).await.is_err());
    assert!(gh.inspect(&repo, &c, &stage).await.is_err());
    assert!(gh.inspect(&repo, &c, &stage).await.is_err());
    assert_eq!(gh.inspect(&repo, &c, &stage).await?, Status::Waiting);
    assert_eq!(
        gh.inspect(&repo, &c, &stage).await?,
        Status::CheckFailed(FailedCheck {
            app_id: 871,
            run_id: 8244
        })
    );
    assert_eq!(gh.inspect(&repo, &c, &stage).await?, Status::Ready);
    assert!(
        gh.merge(&repo, &c, &stage)
            .await
            .unwrap_err()
            .to_string()
            .contains("visibility")
    );
    assert_eq!(gh.merge(&repo, &c, &stage).await?, merge);
    assert_eq!(
        gh.inspect(&repo, &c, &stage).await?,
        Status::Merged(merge.clone())
    );
    mock.await??;

    // Re-inspecting after a lost merge response is read-only. The exact
    // confirmed merge may advance the remote base, a later commit may not.
    let mut spec = ProjectSpec::observe("Station", "Keep signs current");
    spec.repos.push(repo.clone());
    let mut pending = c.clone();
    pending.staged.insert(repo.name.clone(), stage.clone());
    let mut recovery = vec![Call {
        route: "POST /app/installations/29/access_tokens".into(),
        status: 201,
        response: test_token("read"),
        body: Some(
            json!({"repository_ids":[321],"permissions":{"contents":"read","pull_requests":"read",
            "checks":"read","administration":"read","statuses":"read"}}),
        ),
    }];
    let failure = FailedPublication {
        candidate: c.id.clone(),
        repo: repo.name.clone(),
        app_id: 871,
        run_id: 8244,
        enrollment: digest(&enrollment),
        journal: digest(&pending.staged),
    };
    let mut closed = pr.clone();
    closed["state"] = json!("closed");
    closed["closed_at"] = json!("2026-12-29T00:00:00Z");
    closed["merged_at"] = Value::Null;
    recovery.push(get("/pulls/9", pr));
    recovery.push(get("/pulls/9", completed.clone()));
    for path in [
        "/merged",
        "/base/sha",
        "/head/sha",
        "/head/repo/id",
        "/number",
        "/closed_at",
    ] {
        let mut ambiguous = closed.clone();
        *ambiguous.pointer_mut(path).unwrap() = Value::Null;
        recovery.push(get("/pulls/9", ambiguous));
    }
    for (tip, app, run) in [
        ("moved", 871, 8244),
        (head.as_str(), 872, 8244),
        (head.as_str(), 871, 8245),
        (head.as_str(), 871, 8244),
    ] {
        recovery.push(get("/pulls/9", closed.clone()));
        recovery.push(get(
            &format!("/git/ref/heads/{branch}"),
            json!({
                "ref":format!("refs/heads/{branch}"), "object":{"type":"commit","sha":tip}
            }),
        ));
        if tip == head {
            recovery.push(get(&format!("/commits/{head}/check-runs?filter=latest&per_page=100"), json!({
                "total_count":1, "check_runs":[{"id":run,"name":"rail","app":{"id":app},"status":"completed","conclusion":"failure","head_sha":head}]
            })));
        }
    }
    for tip in [
        Some(merge.clone()),
        Some(merge.clone()),
        Some("9".repeat(40)),
        None,
    ] {
        recovery.push(get("/pulls/9", completed.clone()));
        recovery.extend(receipts());
        if let Some(tip) = tip {
            let mut base = prerequisites();
            base.last_mut().unwrap().response = json!({"object":{"sha":tip}});
            recovery.extend(base);
        }
    }
    let listener = fixture_listener().await?;
    let client = fixture_client(&listener)?;
    let mock = tokio::spawn(serve(listener, recovery));
    let reader = GitHub::issue(
        &enrollment,
        client,
        Zeroizing::new("fixture-jwt".to_string()),
        true,
    )
    .await?;
    assert!(
        gh.confirm_closed(&repo, &pending, &stage, &failure)
            .await
            .is_err(),
        "reader required"
    );
    assert!(
        !reader
            .confirm_closed(&repo, &pending, &stage, &failure)
            .await?
    );
    for _ in 0..10 {
        assert!(
            reader
                .confirm_closed(&repo, &pending, &stage, &failure)
                .await
                .is_err()
        );
    }
    assert!(
        reader
            .confirm_closed(&repo, &pending, &stage, &failure)
            .await?
    );
    assert_eq!(
        reader.inspect_branches(&spec, Some(&pending)).await?[&repo.name],
        merge
    );
    pending.staged.get_mut(&repo.name).unwrap().merge = Some(merge.clone());
    assert_eq!(
        reader.inspect_branches(&spec, Some(&pending)).await?[&repo.name],
        merge
    );
    assert!(
        reader
            .inspect_branches(&spec, Some(&pending))
            .await
            .unwrap_err()
            .to_string()
            .contains("base revision")
    );
    pending.staged.get_mut(&repo.name).unwrap().merge = Some("9".repeat(40));
    assert!(
        reader
            .inspect_branches(&spec, Some(&pending))
            .await
            .unwrap_err()
            .to_string()
            .contains("unexpected")
    );
    mock.await??;
    Ok(())
}

#[tokio::test]
async fn discovery_uses_only_project_names_and_only_read_access() -> Result<()> {
    let mut repo = kithrail_project::example()?.0.repos.remove(0);
    repo.remote = "fixture/app".into();
    repo.branch = "release/test".into();
    let app = Discovery {
        app_id: 11,
        installation_id: 29,
        expires: now() + 3600,
    };
    let grant = |response| Call {
        route: "POST /app/installations/29/access_tokens".into(),
        status: 201,
        response,
        body: Some(
            json!({"repositories":["app"],"permissions":{"contents":"read",
            "pull_requests":"read","checks":"read","administration":"read","statuses":"read"}}),
        ),
    };
    let repository = || {
        get(
            "",
            json!({"id":321, "full_name":"fixture/app", "archived":false,
        "disabled":false,"allow_merge_commit":true, "private":false, "visibility":"public"}),
        )
    };
    let required = |v| {
        get(
            "/branches/release%2Ftest/protection/required_status_checks",
            v,
        )
    };
    for case in [
        "ok",
        "unprotected",
        "bypass",
        "wrong token",
        "missing permissions",
        "extra permission",
        "duplicate",
        "unknown producer",
    ] {
        let mut token = test_token("read");
        match case {
            "wrong token" => token["permissions"]["contents"] = json!("write"),
            "missing permissions" => token["permissions"] = Value::Null,
            "extra permission" => token["permissions"]["workflows"] = json!("write"),
            _ => {}
        }
        let mut steps = vec![grant(token)];
        let mut checks = json!({"strict":true,"checks":[{"context":"tests / CI","app_id":871}]});
        match case {
            "unknown producer" => checks["checks"][0]["app_id"] = json!(-1),
            "duplicate" => {
                checks["checks"] = json!([{"context":"tests / CI","app_id":871},{"context":"tests / CI","app_id":123}])
            }
            "bypass" => checks["strict"] = json!(false),
            _ => {}
        }
        if !matches!(
            case,
            "wrong token" | "missing permissions" | "extra permission"
        ) {
            steps.push(repository());
            let mut call = required(checks);
            if case == "unprotected" {
                call.status = 404;
            }
            steps.push(call);
        }
        let listener = fixture_listener().await?;
        let client = fixture_client(&listener)?;
        let mock = tokio::spawn(serve(listener, steps));
        let inspected = discovery::resolve(
            &client,
            Zeroizing::new("fixture-jwt".into()),
            app,
            std::slice::from_ref(&repo),
            vec!["app".into()],
        )
        .await;
        mock.await??;
        if case == "ok" {
            let targets = inspected?;
            let rule = &targets[&repo.name];
            assert_eq!(rule.repository_id, 321);
            assert_eq!(rule.visibility, Visibility::Public);
            assert_eq!(rule.checks, Map::from([("tests / CI".into(), 871)]));
            assert_eq!(rule.branch, repo.branch);
        } else {
            assert!(inspected.is_err(), "{case} should prevent enrollment");
        }
    }
    Ok(())
}

fn test_token(access: &str) -> Value {
    json!({"token":"fixture-installation","permissions":{"contents":access,
        "pull_requests":access, "metadata":"read", "checks":"read",
        "administration":"read", "statuses":"read"}})
}
