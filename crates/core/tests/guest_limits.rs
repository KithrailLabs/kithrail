use kithrail_core::{GuestRequirements, Needs, ProjectSpec};

#[test]
fn unspecified_guest_minima_do_not_change_prior_signed_records() {
    let old = r#"{"version":1,"name":"ferry","vision":"crossings","repos":[],"toolchains":{},"dependencies":[],"checks":[],"skills":[],"tools":[],"architecture":"","min_disk_mib":0,"protected_paths":[],"publish":false,"allowed_providers":["local"]}"#;
    let mut spec: ProjectSpec = serde_json::from_str(old).unwrap();
    assert_eq!(spec, ProjectSpec::observe("ferry", "crossings"));
    assert_eq!(serde_json::to_string(&spec).unwrap(), old);
    let mut needs = Needs::default();
    spec.apply_minima(&mut needs);
    assert_eq!(needs, Needs::default());
    spec.guest_requirements = GuestRequirements {
        memory_mib: 8192,
        cores: 4,
        seconds: 300,
        ..Default::default()
    };
    spec.min_disk_mib = 65536;
    let encoded = serde_json::to_vec(&spec).unwrap();
    assert_eq!(
        serde_json::from_slice::<ProjectSpec>(&encoded).unwrap(),
        spec
    );
    needs.seconds = 600;
    spec.apply_minima(&mut needs);
    assert_eq!(
        (needs.cores, needs.ram_mib, needs.disk_mib, needs.seconds),
        (4, 8192, 65536, 600)
    );
    assert!(serde_json::from_str::<ProjectSpec>(r#"{"guest_requirements":{"net":1}}"#).is_err());
}
