use kithrail_core::*;
use kithrail_project::*;
use kithrail_protocol::{b64, prop::*};
const INPUT: &str = "assets/shelter/prop.kithrail.json";
const OUTPUT: &str = "assets/shelter/asset.glb";
fn setup() -> ProjectSpec {
    let mut spec = ProjectSpec::observe("Transit", "Create a passenger station");
    spec.tools.push(TOOL.to_owned());
    spec.repos.push(Repository {
        name: "game".into(),
        branch: "main".into(),
        remote: "team/game".into(),
        revision: "5".repeat(40),
        inputs: vec!["assets".into()],
        excluded: vec![],
        writable: vec!["assets".into()],
        generated: vec![OUTPUT.into()],
    });
    spec
}
fn candidate(spec: &ProjectSpec) -> ChangeSet {
    let file = |name: &str, bytes: &[u8], producer: Option<String>| Change {
        repo: "game".into(),
        path: name.into(),
        before: None,
        executable: false,
        data: Some(b64(bytes)),
        producer,
    };
    ChangeSet {
        version: 1,
        task: "station".into(),
        spec: digest(spec),
        bases: spec.revisions(),
        summary: "Add the new transit shelter".into(),
        changes: vec![
            file(
                INPUT,
                include_bytes!("../../../examples/station/prop.kithrail.json"),
                None,
            ),
            file(OUTPUT, b"glTF\0", Some(TOOL.into())),
        ],
    }
}
#[test]
fn requires_exact_sibling_destination_and_opt_in() {
    let spec = setup();
    assert!(candidate(&spec).validate(&spec, "station").is_ok());
    for i in 0..7 {
        let mut s = spec.clone();
        match i {
            0 => s.tools.clear(),
            1 => s.repos[0].generated.clear(),
            2 => s.repos[0].writable.clear(),
            3 => s.repos[0].excluded.push(OUTPUT.into()),
            4 => s.protected_paths.push(format!("game/{OUTPUT}")),
            5 => s.protected_paths.push(INPUT.into()),
            _ => s.repos[0].generated = vec!["assets".into()],
        }
        assert!(candidate(&s).validate(&s, "station").is_err());
    }
    for i in 0..7 {
        let mut cs = candidate(&spec);
        match i {
            0 => cs.changes[1].producer = None,
            1 => cs.changes[1].executable = true,
            2 => cs.changes[0].path = "assets/next/prop.kithrail.json".into(),
            3 => cs.changes[0].data = None,
            4 => cs.changes[1].data = None,
            5 => {
                cs.changes.remove(0);
            }
            _ => cs.changes[0].data = Some(b64(b"{}")),
        }
        assert!(cs.validate(&spec, "station").is_err());
    }
}
#[test]
fn geometry_rejects_unbounded_and_external_inputs() {
    let valid: serde_json::Value =
        serde_json::from_str(include_str!("../../../examples/station/prop.kithrail.json")).unwrap();
    for field in [
        ("shape", "mesh"),
        ("source", "file://host"),
        ("script", "run"),
    ] {
        let mut v = valid.clone();
        v["parts"][0][field.0] = field.1.into();
        assert!(Prop::parse(&serde_json::to_vec(&v).unwrap()).is_err());
    }
    let mut p = Prop::parse(&serde_json::to_vec(&valid).unwrap()).unwrap();
    p.parts.truncate(1);
    p.parts[0].size_mm[0] = 0;
    assert!(p.validate().is_err());
    p.parts[0].size_mm[0] = 1_000;
    p.parts[0].yaw = 4;
    assert!(p.validate().is_err());
    p.parts[0].yaw = 0;
    p.parts.resize(97, p.parts[0].clone());
    assert!(p.validate().is_err());
    assert!(Prop::parse(&vec![b' '; MAX_SOURCE + 1]).is_err());
}
