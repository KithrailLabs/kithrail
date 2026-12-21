use kithrail_core::{Check, ProjectSpec, Repository, digest};

#[test]
fn optional_output_preserves_legacy_recipes_and_changes_signed_inputs() {
    let old = r#"{"name":"capacity","repo":"train","argv":["python3","check.py"],"visual":false}"#;
    let check: Check = serde_json::from_str(old).unwrap();
    assert_eq!(serde_json::to_string(&check).unwrap(), old);
    let mut spec = ProjectSpec::observe("Platform", "Check the boarding policy");
    spec.repos.push(Repository {
        name: "train".into(),
        remote: "local/train".into(),
        branch: "main".into(),
        revision: "a".repeat(40),
        inputs: vec!["check.py".into()],
        writable: vec![],
        generated: vec![],
        excluded: vec![],
    });
    spec.checks.push(check.clone());
    spec.check().unwrap();
    let before = digest(&spec);
    for malformed in [
        "",
        "  \n\t",
        "a\u{1b}[1m",
        "a\0",
        "a\rb",
        "a�",
        &"車".repeat(1366),
    ] {
        spec.checks[0].expected_stdout = Some(malformed.into());
        assert!(spec.check().is_err(), "{malformed:?}");
    }
    spec.checks[0].expected_stdout = Some("Boarding\t車\r\nTrue".into());
    spec.check().unwrap();
    assert_ne!(before, digest(&spec));
    assert_ne!(digest(&check), digest(&spec.checks[0]));
    assert_eq!(
        spec,
        serde_json::from_slice::<ProjectSpec>(&serde_json::to_vec(&spec).unwrap()).unwrap()
    );
    spec.toolchains
        .insert("display".into(), "xvfb-software".into());
    spec.checks[0].visual = true;
    assert!(spec.check().is_err());
    spec.checks[0].expected_stdout = None;
    spec.check().unwrap();
    let legacy_visual = digest(&spec);
    for invalid in [
        "",
        " ",
        " ready",
        "ready ",
        "ready\n",
        "ab\ncd",
        "\u{1b}[1m",
        "Scene\tready",
        "済",
        &"A".repeat(161),
    ] {
        spec.checks[0].capture_after_stdout = Some(invalid.into());
        assert!(spec.check().is_err(), "{invalid:?}");
    }
    for line in ["Scene ready", &"A".repeat(160)] {
        spec.checks[0].capture_after_stdout = Some(line.into());
        spec.check().unwrap();
        assert_ne!(legacy_visual, digest(&spec));
    }
    spec.checks[0].visual = false;
    assert!(spec.check().is_err());
    spec.checks[0].capture_after_stdout = None;
    spec.checks[0].visual = true;
    spec.check().unwrap();
    assert_eq!(legacy_visual, digest(&spec));
}
