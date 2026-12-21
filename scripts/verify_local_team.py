#!/usr/bin/env python3
"""Opt-in offline exercise with real model processes, an isolated guest and disposable Git.

Provide a directory of named catalog weights. The user profile and provider
credentials are never loaded. A failure to get meaningful evidence fails the run.
"""
import argparse
import base64
import json
from pathlib import Path
import shutil
import sys
import subprocess
import tempfile
import time
from soak import Control
from verify_install import wait_for_capacity


def git(path,*args):
    return subprocess.check_output(["/usr/bin/git","-c","user.name=Test","-c","user.email=test@example.invalid",
        "-c","core.hooksPath=/dev/null","-c","commit.gpgSign=false",*args],cwd=path,
        env={"PATH":"/usr/bin:/bin","HOME":str(path),"TMPDIR":tempfile.gettempdir(),
             "GIT_CONFIG_NOSYSTEM":"1","GIT_CONFIG_GLOBAL":"/dev/null"},text=True).strip()


def code_fixture(root,spec,multi,nested=False):
    repo=root/"demo"
    repo.mkdir()
    git(repo,"init","-b","main","-q")
    prefix="src/" if nested else ""
    if nested:
        (repo/"src").mkdir()
        (repo/"src/night_route.sh").write_text("echo uptown\n")
        (repo/"AGENTS.md").write_text("Keep the shell script and the station sign as separate one-line files. Preserve unrelated services.\n")
    (repo/prefix/"route.sh").write_text("echo uptown\n")
    files=[prefix+"route.sh"]
    if multi:
        (repo/prefix/"sign.txt").write_text("uptown\n")
        files.append(prefix+"sign.txt")
    inputs=["src","AGENTS.md"] if nested else files
    git(repo,"add",*inputs)
    git(repo,"commit","-qm","Base")
    spec.update(repos=[dict(name="demo",remote="fixture/demo",branch="main",revision=git(repo,"rev-parse","HEAD"),
        inputs=inputs,writable=["src"] if nested else files)],checks=[dict(name="destination",repo="demo",
        argv=["/bin/sh","-ec",'[ "$(sh route.sh)" = downtown ] || { echo expected downtown >&2; exit 1; }'])])
    title="In repository demo, change route.sh to print downtown instead of uptown. Preserve the shell script format."
    if multi:
        title="In repository demo, change route.sh to print downtown and sign.txt to contain downtown. Replace uptown in both files. Keep the shell command in route.sh and plain text in sign.txt."
        spec["checks"][0]["argv"][2]+='; [ "$(cat sign.txt)" = downtown ] || { echo check sign.txt >&2; exit 2; }'
    if nested:
        spec["checks"][0]["argv"][2]="cd src; "+spec["checks"][0]["argv"][2]+'; [ "$(sh night_route.sh)" = uptown ]'
    return repo,files,title


def rust_fixture(root,spec):
    repo=root/"demo"
    (repo/"src").mkdir(parents=True)
    (repo/"tests").mkdir()
    git(repo,"init","-b","main","-q")
    (repo/"Cargo.toml").write_text('[package]\nname = "passengers"\nversion = "0.1.0"\nedition = "2024"\n')
    (repo/"Cargo.lock").write_text('version = 4\n\n[[package]]\nname = "passengers"\nversion = "0.1.0"\n')
    (repo/"AGENTS.md").write_text("Keep published Rust signatures unchanged. Leave the station data in place.\n")
    prefix="pub const STATIONS: &[&str] = &[\n"+"".join(f'    "Valley station {i}",\n' for i in range(640))+"];\n\n"
    function="pub fn available_seats(capacity: u32, reserved: u32) -> u32 {\n    capacity - reserved\n}\n"
    suffix="\npub fn station(id: usize) -> Option<&'static str> {\n    STATIONS.get(id).copied()\n}\n"
    (repo/"src/lib.rs").write_text(prefix+function+suffix)
    # The approved source snapshot is much bigger than the compilation inputs.
    (repo/"src/unneeded.bin").write_bytes(b"\x8f"*(9*1024*1024))
    (repo/"tests/passengers.rs").write_text("""use passengers::*;
#[test] fn overbooked() { assert_eq!(available_seats(1, 2), 0); }
#[test] fn edge_cases() {
    for capacity in [0, 1, 8, 500, u32::MAX] {
        for reserved in [0, 1, 8, 9, 501, u32::MAX] {
            assert_eq!(available_seats(capacity,reserved), capacity.saturating_sub(reserved));
        }
    }
}
#[test] fn station_names() {
    assert_eq!(station(0), Some("Valley station 0"));
    assert_eq!(station(639), Some("Valley station 639"));
    assert_eq!(station(640), None);
}
""")
    inputs=["src","tests","Cargo.toml","Cargo.lock","AGENTS.md"]
    git(repo,"add",*inputs)
    git(repo,"commit","-qm","Pinned passenger service")
    spec.update(repos=[dict(name="demo",remote="fixture/demo",branch="main",revision=git(repo,"rev-parse","HEAD"),
        inputs=inputs,writable=["src"])],toolchains={"rust":"1.99.1"},
        checks=[dict(name="seats",repo="demo",argv=["cargo","test","--locked","--offline"])])
    title=("Fix available_seats in src/lib.rs to return capacity minus reserved, with a minimum of zero "
           "when the train is overbooked. Use saturating subtraction. Keep the signature and station data unchanged.")
    return repo,title,prefix,function,suffix


def pinned_self_fixture(root, spec):
    """Exercise the user-facing ProjectSpec with the exact pinned revision."""
    source = Path(__file__).resolve().parents[1]
    template = source / "examples/kithrail-regression.json"
    spec.clear()
    spec.update(json.loads(template.read_text()))
    project, = spec["repos"]
    test, = project["writable"]
    if (project["name"] != "kithrail" or test != "crates/providers/tests/thread_budget.rs"
            or set(spec["protected_paths"]) != {"kithrail/crates/providers/src/threads.rs","kithrail/scripts/check_threads.rs"}
            or spec["publish"] or spec["allowed_providers"] != ["local"]):
        raise RuntimeError("Unexpected self-project permissions")
    repo = root / "fixture"
    repo.mkdir()
    git(repo, "init", "-q", "-b", "main")
    # Use only local object storage. Do not copy the user's uncommitted
    # files, establish an origin, or follow submodules.
    revision = git(source, "rev-parse", "--verify", "HEAD^{commit}")
    project["revision"] = revision
    if len(revision) != 40 or any(c not in "0123456789abcdef" for c in revision):
        raise ValueError("Expected a pinned commit")
    git(repo, "-c", "protocol.allow=never", "-c", "protocol.file.allow=always",
        "fetch", "--no-tags", "--no-recurse-submodules", "--depth=1", "-q", str(source), revision)
    git(repo, "checkout", "-q", "-b", "main", "FETCH_HEAD")
    if git(repo,"rev-parse","HEAD") != revision or (repo / test).exists() or git(repo,"remote"):
        raise RuntimeError("Expected the pinned base and a missing integration test")
    return repo, template.with_suffix(".txt").read_text().strip(), test


def fixture_baseline(node, project, *, boot_retries=0):
    """Only the disposable example may retry a memory hold before any check ran."""
    while True:
        node.rpc("baseline", project=project)
        for _ in range(240):
            state = node.rpc("status", project=project)
            report = state["baseline"]
            if report and not state["jobs"]:
                break
            time.sleep(.5)
        else:
            raise RuntimeError("Timed out checking the baseline")
        if report["spec"] != state["spec_hash"]:
            raise RuntimeError("The new baseline failed to match the project revision")
        if not (boot_retries and report["failure"] == "Interrupted by local or project policy"
                and report["phase"] == "preparing the private VM" and not report["checks"]
                and state["blocked"] in ("Memory pressure", "Waiting for memory to settle")):
            return report
        boot_retries -= 1
        print("Memory pressure interrupted guest startup. Waiting to retry.", flush=True)
        ready = wait_for_capacity(node.rpc, project)
        if ready["spec_hash"] != report["spec"]:
            raise RuntimeError("Project changed while waiting for guest capacity")


def revised_baseline(node, project, *, boot_retries=0):
    report = fixture_baseline(node, project, boot_retries=boot_retries)
    if not report["passed"] or report["failure"]:
        raise RuntimeError("The new baseline failed "+str(report)[:400])
    return report


def check_self_adoption(root, node, project, candidate, task, patch, base, target, detections):
    """Play the operator in the temporary, remote-free fixture only."""

    repo = root / "fixture"
    if (repo.resolve(strict=True) != repo or not (repo/".git").is_dir()
            or (repo/".git").resolve(strict=True) != repo/".git"
            or git(repo, "rev-parse", "--show-toplevel") != str(repo)
            or git(repo, "remote") or git(repo, "branch", "--show-current") != "main"
            or git(repo, "rev-parse", "HEAD") != base or git(repo, "status", "--porcelain")
            or target != "crates/providers/tests/thread_budget.rs" or (repo/target).exists()):
        raise RuntimeError("Expected an unchanged, disposable, remote-free self-project")

    def refused(reason, **kw):
        try:
            node.rpc("adoption", project=project, candidate=candidate, **kw)
        except RuntimeError as error:
            if reason not in str(error):
                raise
        else:
            raise RuntimeError("An unconfirmed Git revision was accepted")

    refused("not committed")
    # Never materialize or execute the proposed Rust file on the host.
    # The new baseline must read it from the new commit in a private VM.
    git(repo, "apply", "--cached", str(patch))
    if git(repo, "diff", "--cached", "--name-status") != "A\t"+target:
        raise RuntimeError("Unexpected self-project index change")
    git(repo, "commit", "-qm", "Exercise the approved test in the disposable fixture")
    first = node.rpc("adoption", project=project, candidate=candidate)["commits"]
    if len(first)!=1 or first[0]["commit"] != git(repo, "rev-parse", "HEAD"):
        raise RuntimeError("Unexpected first commit inspection")
    # Move the branch without changing the tree. Reusing the old confirmation
    # must fail even when the proposal still matches byte for byte.
    git(repo, "commit", "--allow-empty", "-qm", "Exercise revision drift in the fixture")
    refused("branch tips changed", expected=first)
    state = node.rpc("status", project=project)
    if state["gates"][candidate] != "approved" or state["view"]["spec"]["repos"][0]["revision"] != base:
        raise RuntimeError("Stale confirmation changed the proposal or the project pin")
    head = git(repo, "rev-parse", "HEAD")
    tree = git(repo, "rev-parse", "HEAD^{tree}")
    reviewed = node.rpc("adoption", project=project, candidate=candidate)["commits"]
    if (head == first[0]["commit"] or tree != first[0]["tree"]
            or reviewed != [dict(repo="kithrail", base=base, commit=head, tree=tree)]):
        raise RuntimeError("The fresh receipt does not match the verified Git objects")
    node.rpc("adoption", project=project, candidate=candidate, expected=reviewed)
    state = node.rpc("status", project=project)
    record = state["view"]["candidates"][candidate]
    if (state["gates"][candidate] != "adopted" or state["states"][task] != "completed"
            or record["published"] or record["adopted"] != reviewed or state["baseline"]
            or state["view"]["spec"]["repos"][0]["revision"] != head):
        raise RuntimeError("Adoption did not complete the proposal and advance the pin")
    wait_for_capacity(node.rpc, project)
    report = revised_baseline(node, project)
    if (len(report["checks"]) != 1 or report["checks"][0]["output"].splitlines() != detections
            or (repo/target).exists() or git(repo, "remote") or git(repo, "rev-parse", "HEAD") != head):
        raise RuntimeError("The revised self-project did not reproduce all checks in a fresh VM")
    print("Uncommitted and moved revisions refused. Fresh inspection completed the task. "
          "A fourth VM detected all four regressions from the disposable Git commit.",flush=True)


def self_fixture(root, spec):
    """Only the disposable test file is writable. Never enroll the live workspace."""
    source = Path(__file__).resolve().parents[1]
    module = "crates/providers/src/threads.rs"
    target = "crates/providers/tests/thread_budget.rs"
    harness = "check_threads.rs"
    repo = root / "demo"
    (repo / module).parent.mkdir(parents=True)
    (repo / target).parent.mkdir(parents=True)
    shutil.copyfile(source / module, repo / module)
    shutil.copyfile(source / "scripts" / harness, repo / harness)
    (repo / target).write_text('''#[path = "../src/threads.rs"]
mod threads;

use std::time::{Duration, Instant};
use threads::ThreadBudget;

#[test]
fn odd_thread_budget() {
    let mut budget = ThreadBudget::default();
    let now = Instant::now();
    budget.interrupt(5, now);
}
''')
    inputs = [module, target, harness]
    git(repo, "init", "-b", "main", "-q")
    git(repo, "add", *inputs)
    git(repo, "commit", "-qm", "Pin the Kithrail module and isolated regression harness")
    spec.update(name="Kithrail", vision="Prevent regressions in Kithrail local worker thread limits.",
                publish=False, toolchains={"rust": "1.99.1"},
                repos=[dict(name="demo", remote="local/demo", branch="main", revision=git(repo,"rev-parse","HEAD"),
                            inputs=inputs, writable=[target])],
                protected_paths=["demo/"+module, "demo/"+harness],
                checks=[dict(name="threads", repo="demo", argv=[
                    "/bin/sh", "-ec", 'set --; if [ -x /opt/tools/bin/rust-lld ]; then set -- -Clinker=rust-lld -Lnative=/usr/lib; fi; '
                    'rustc "$@" --edition=2024 check_threads.rs -o check_threads && ./check_threads "$@"'])])
    title = ("Complete the odd_thread_budget unit test in crates/providers/tests/thread_budget.rs. "
             "After budget.interrupt(5, now), assert that budget.current(5, now) is 3, "
             "still 3 after 299 seconds, and 5 after 300 seconds. "
             "Use assert_eq! and now + Duration::from_secs for elapsed time. Only edit this test.")
    return repo, title, target


def stage(args,root):
    apple=sys.platform=="darwin"
    exe=root/("Contents/MacOS" if apple else "bin")
    exe.mkdir(parents=True)
    for name,source in [("kithraild",args.daemon),("kithrail-vm",args.vm),("kithrail-model",args.worker)]:
        shutil.copy2(source,exe/name)
    resources=root/("Contents/Resources/kithrail" if apple else "share/kithrail")
    resources.mkdir(parents=True)
    if getattr(args,"gpu",False):
        backend=subprocess.check_output([exe/"kithrail-model","--backend"],text=True).strip()
        if backend not in ("cuda","metal"):
            raise ValueError("GPU exercise requires an accelerated build")
        (resources/"local-backend").write_text(backend+"\n")
    if apple:
        (resources/"image").symlink_to(args.image.resolve(strict=True))
    elif args.image.resolve(strict=True)!=Path("/var/lib/kithrail/image"):
        raise ValueError("Use the installed Linux service image at /var/lib/kithrail/image")
    (resources/"models").symlink_to(args.weights.resolve())
    return exe


def complete_exercise(root,node,cli,project,candidate,task,original):
    bundle=root/"exercise.bundle"
    def blocked(path):
        try:
            node.rpc("finish_example",project=project,candidate=candidate,output=str(path))
        except RuntimeError:
            return
        raise RuntimeError("Unexpected export")
    blocked(root/"exercise.py")
    node.rpc("pause",project=project,paused=True)
    blocked(bundle)
    if bundle.exists():raise RuntimeError("Paused project wrote a file")
    node.rpc("pause",project=project,paused=False)
    saved=json.loads(subprocess.check_output(cli+["finish-example",project,candidate,bundle],cwd=root))
    blocked(bundle)
    current=node.rpc("status",project=project)
    if current["baseline"] or not current["example"] or current["states"][task]!="completed":
        raise RuntimeError("Failed to advance the example and clear its stale baseline")
    if not saved["completed"] or bundle.stat().st_mode & 0o077 or current["view"]["spec"]["repos"][0]["revision"]!=saved["commit"]:
        raise RuntimeError("Unexpected completion receipt")
    git(root,"clone","--bare",str(bundle),"archive")
    archive=root/"archive"
    git(archive,"fsck","--strict")
    if (git(archive,"rev-parse","HEAD")!=saved["commit"]
            or git(archive,"diff","--name-only","baseline","main")!="boarding.py"
            or git(archive,"cat-file","blob","main:check_boarding.py")!=(original/"check_boarding.py").read_text().strip()):
        raise RuntimeError("The bundle has unaudited changes")
    duplicate=root/"copy.bundle"
    node.rpc("finish_example",project=project,candidate=candidate,output=str(duplicate))
    if duplicate.read_bytes()!=bundle.read_bytes():raise RuntimeError("The Git bundle changed")
    wait_for_capacity(node.rpc, project)
    revised_baseline(node, project, boot_retries=2)
    print("Completed the exercise. Verified Git bundle, both revisions, repeat export and passing baseline in a fresh guest.")


def check_measurements(node, project, objective, state, ident, result):
    """Cross-check the three VM receipts against the bytes of the actual edit."""
    candidate = state["view"]["candidates"][ident]
    status = state["goal_status"][objective]
    metric = state["view"]["goals"][objective]["target"]
    if (metric["check"] != "destination" or metric["value"] != "32.0"
            or metric["comparison"] != "at_most" or metric != candidate["measurement"]
            or status["phase"] != "Awaiting integration" or status["candidate"] != ident):
        raise RuntimeError("The final proposal lost its pinned goal or bypassed integration")
    changes = result["changes"]
    if len(changes) != 1 or changes[0]["path"] != "route.sh":
        raise RuntimeError("Expected a single script edit")
    size = len(base64.b64decode(changes[0]["data"], validate=True))
    receipts = [*candidate["checks"], *(check for vote in candidate["reviews"].values() for check in vote["reruns"])]
    proofs = {f["proof"] for f in receipts}
    if (size > 32 or len(proofs) != 3 or len(receipts) != 3 or len(status["observations"]) != 3
            or proofs != {f["proof"] for f in status["observations"]}):
        raise RuntimeError("Missing or inconsistent goal readings")
    expected = {v["reruns"][0]["proof"]: v["reviewer"] for v in candidate["reviews"].values()}
    for run in status["observations"]:
        proof = run["proof"]
        if not run["available"] or run["reviewer"] != expected.get(proof):
            raise RuntimeError("The goal hides a receipt or attributes it to another reviewer")
        receipt = node.rpc("evidence", project=project, object=proof, inspect=True)
        report, check = receipt["report"], receipt["validation"]
        if (check["problem"] or check["historical"] or not check["goal"] or report["status"] != 0
                or report["artifact"] != candidate["artifact"] or report["stdout"].strip() != str(size)):
            raise RuntimeError("A guest measurement disagrees with the proposal")
    print(f"Measured {size} bytes in all three guests against a limit of 32.0. Verified the proposed bytes.")


def check_provider_trial(state, expected_models=()):
    """Verify that selecting services never creates authority to use them."""
    spec=state["view"]["spec"]
    if (spec["allowed_providers"]!=["claude","codex","cursor","local"] or spec["publish"]
            or state["accounts"] or any(b["provider"]!="local" for b in state["bindings"])
            or any(item["provider"]!="local" for item in state["model_usage"])):
        raise RuntimeError("Unexpected provider grant, use or publication in the offline trial")
    if not expected_models:
        if (not state["view"]["project_paused"] or state["validation"] or state["bindings"]
                or state["jobs"] or state["model_usage"] or state["view"]["agents"]):
            raise RuntimeError("Provider trial must start paused with no workers")
    else:
        successful={item["model"] for item in state["model_usage"]
                    if item["calls"]>item["failures"]+item["interruptions"]}
        if successful!=set(expected_models) or not state["validation"]:
            raise RuntimeError("Missing local exercise or validation on the provider trial")
        print("Only the assigned local team ran. No account, hosted call or publication.",flush=True)


def test(args,root):
    exe=stage(args,root)
    home=root/"state"
    cli=[exe/"kithraild","--home",home,"--key-file",root/"key"]
    node=Control(home)
    proc=subprocess.Popen(cli+["serve","--offline"],cwd=root,stdin=subprocess.DEVNULL)
    try:
        for _ in range(100):
            if proc.poll() is not None:raise RuntimeError("startup failed")
            if (home/"control.sock").exists() and node.rpc("status")["health"]["total_mib"]:break
            time.sleep(.1)
        spec=dict(version=1,name="Railways",vision="A railway across a small valley.",allowed_providers=["local"])
        title="Write a very short specification for an express train that skips intermediate stations. Submit the summary as the deliverable and no edits."
        roots={}
        if args.boarding:
            original=Path(__file__).resolve().parents[1]/"examples/boarding"
            # An independent copy only for git apply --check. The daemon
            # receives no checkout path. All Python runs happen inside guests.
            repo=root/"demo"
            repo.mkdir()
            git(repo,"init","-b","main","-q")
            for name in ["boarding.py","check_boarding.py"]:
                shutil.copyfile(original/name,repo/name)
            git(repo,"add","boarding.py","check_boarding.py")
            git(repo,"commit","-qm","Base")
            title=(original/"OBJECTIVE.txt").read_text().strip()
        elif args.self_test:
            repo,title,target=(pinned_self_fixture if args.self_project else self_fixture)(root,spec)
            roots[spec["repos"][0]["name"]]=str(repo)
        elif args.large:
            repo,title,prefix,function,suffix=rust_fixture(root,spec)
            roots["demo"]=str(repo)
        elif args.code:
            repo,files,title=code_fixture(root,spec,args.multi,args.nested)
            if args.measured:
                spec["checks"][0]["argv"][2] += "; wc -c < route.sh"
                title += " Keep route.sh within 32 bytes."
            roots["demo"]=str(repo)
        if args.pilot:
            from pilot_dependencies import reviewed_pilot
            spec=reviewed_pilot()
            if args.code or spec["publish"] or spec["allowed_providers"]!=["local"]:
                raise ValueError("pilot must be local planning only")
            roots={r["name"]:str((args.pilot/r["name"]).resolve(strict=True)) for r in spec["repos"]}
            title="Plan a passenger rail link between two generated towns in the game. Include station art in game.shared, Studio export and a gameplay test in game.godot."
        if args.broad:
            spec["vision"]="A practical passenger handbook for a small valley railway."
            title=("Produce a rider information pack for the valley railway. The bicycle policy and the accessible boarding "
                   "instructions are independent sections with one practical example each. A final trip guide must use both sections.")
        if args.outline:
            title=("Implement a stop index and design station artwork, then write an integration test.\n"
                   "Acceptance criteria:\n- The test exercises all three stations")
        if args.boarding:
            providers=["--provider","codex","--provider","claude","--provider","cursor"] if args.provider_trial else []
            created=json.loads(subprocess.check_output(cli+["example",*providers],cwd=root,text=True,timeout=20))
            p,oid=created["project"],created["objective"]
            current=node.rpc("status",project=p)
            spec=current["view"]["spec"]
            if not current["example"] or not current["replicated_input"] or current["bindings"] or current["contribution"]["enabled"]:
                raise RuntimeError("Example was not private and idle at creation")
            if current["view"]["objectives"][oid]["title"]!=title or spec["repos"][0]["writable"]!=["boarding.py"]:
                raise RuntimeError("Example scope or objective changed")
            if args.provider_trial:
                check_provider_trial(current)
                node.rpc("pause",project=p,paused=False)
            elif current["view"]["paused"] or spec["allowed_providers"]!=["local"]:
                raise RuntimeError("Default exercise must start locally without hosted permissions")
        else:
            p=node.rpc("create",spec=spec)["project"]
        state=node.rpc("status")
        limits=state["contribution"]
        limits=dict(limits,slots=1,enabled=True)
        if args.self_test or args.boarding:
            config=state["resource_limits"]
            # The two-file Python exercise fits the same small guest as team_trial.
            config["guest"]["memory_mib"]=1024 if args.self_test else 512
            node.rpc("contribute",settings=limits,limits=config,expected=state["limits_hash"])
            wait_for_capacity(node.rpc,p,timeout=min(600,args.timeout))
        else:
            node.rpc("contribute",settings=limits)
        if args.large or args.self_test:
            node.rpc("setup_environment",project=p,roots=roots,validation=True,approved_spec=node.rpc("status",project=p)["spec_hash"])
        if args.large or args.boarding or args.self_test:
            baseline=fixture_baseline(node,p,boot_retries=2 if args.boarding else 0)
            error="missing regression coverage" if args.self_test else "overbooked" if args.large else "AssertionError"
            if (baseline["passed"] or baseline["failure"] or not baseline["checks"]
                    or baseline["checks"][0]["status"]==0 or error not in baseline["checks"][0]["output"]):
                raise RuntimeError("Expected failing regression in the baseline: "+str(baseline)[:1200])
            if args.large:
                stats=baseline["sources"]
                if not stats["layered"] or stats["transferred"]>=1024*1024 or stats["requested"]>=stats["files"]:
                    raise RuntimeError("The baseline copied unused inputs: "+str(stats))
                print("Selective input transfer",stats,flush=True)
            print("Verified failing baseline in private guest",flush=True)
        node.rpc("pause",project=p,paused=True)
        if args.code:
            roles={"qwen3-0.6b-q8":["classify"],"qwen2.5-coder-1.5b-q4":["implement"],"qwen3-1.7b-q8":["review","assist"],"qwen3-4b-q4":["plan","review"]}
        else:
            roles={"qwen3-0.6b-q8":["draft","classify"],"qwen2.5-coder-1.5b-q4":["review"],"qwen3-1.7b-q8":["review"]}
        if args.pilot:
            roles={"qwen3-1.7b-q8":["plan"]}
        if args.broad:
            roles={"qwen3-4b-q4":["plan"]}
        if args.outline:
            roles={"qwen3-0.6b-q8":["classify"]}
        team=[dict(model=key,skills=skills,gpu=args.gpu) for key,skills in roles.items()]
        node.rpc("setup_team",project=p,team=team,while_active=args.while_active,roots=roots,
                 approved_spec=node.rpc("status",project=p)["spec_hash"],validation=not (args.pilot or args.outline or args.broad))
        if args.self_test:
            configured=node.rpc("status",project=p)
            if configured["view"]["spec"]["publish"] or not configured["validation"]:
                raise RuntimeError("Self-project needs proposal mode with isolated checks")
        if args.code:
            if not args.boarding:
                flags = ["--goal-check", "destination", "--at-most", "32.0"] if args.measured else []
                oid = json.loads(subprocess.check_output(cli+["objective",p,title,*flags],
                                                         cwd=root, text=True, timeout=20))["objective"]
            policy = node.rpc("status",project=p)["view"]["goals"][oid]
            if not policy["persistent"] or bool(policy.get("target")) != args.measured:
                raise RuntimeError("Unexpected continuation or measurement settings")
        else:
            oid=node.rpc("objective",project=p,title=title)["objective"]
        if args.code and args.manual_plan:
            if args.self_test:
                criteria=["The Rust test passes for the original source and detects errors in rounding and both expiry boundaries."]
                if args.self_project:
                    criteria.append("The reduced limit must apply immediately at the instant of interruption.")
                key="threads"
            else:
                criteria=["Running sh route.sh prints downtown."]
                key="route"
            node.rpc("plan",project=p,objective=oid,revision=1,tasks=[dict(key=key,domain="code",title=title,criteria=criteria)])
        node.rpc("pause",project=p,paused=False)
        stop=time.monotonic()+args.timeout
        last=None
        logged_failures=set()
        stalled=0
        while time.monotonic()<stop:
            reply=node.rpc("status")
            view=reply["view"]
            if args.self_test and len(view["tasks"])>1:
                raise RuntimeError("One unit test requires a single complete task, including its imports")
            if reply["accounts"] or any(b["provider"]!="local" for b in reply["bindings"]):
                raise RuntimeError("Unexpected provider")
            current=([a["model"] for a in view["agents"].values()],list(reply["states"].values()),[j["label"] for j in reply["jobs"]],
                     list(reply["gates"].values()),[len(c["reviews"]) for c in view["candidates"].values()],reply["blocked"])
            if current!=last:
                for candidate in view["candidates"].values():
                    if candidate["reviews"]:
                        print([r["evidence"][:360] for r in candidate["reviews"].values()],flush=True)
                print(current,reply["health"]["free_mib"],flush=True)
                if args.self_test:
                    for key,queue in reply.get("validation_queue",{}).items():
                        if queue["needs_another_device"] and not queue["remote"]:
                            raise RuntimeError("The learned plan requires independent validation by another trusted device. "
                                               "This rehearsal has one device and cannot approve a high-risk change.")
                    for key,candidate in view["candidates"].items():
                        if reply["gates"][key]=="failed" and key not in logged_failures:
                            logged_failures.add(key)
                            for check in candidate["checks"]:
                                if not check["passed"]:
                                    proof=node.rpc("evidence",project=p,object=check["proof"])
                                    print("Guest failure",repr(proof.get("stderr","")[:800]),flush=True)
                last=current
            if args.broad:
                if view["attempts"] or view["candidates"] or reply["bids"] or reply["accounts"]:
                    raise RuntimeError("Planner attempted implementation")
                if any(a["error"] for a in reply["activity"]):
                    raise RuntimeError(str(reply["activity"][:3]))
                if view["tasks"] and view["knowledge"] and not reply["jobs"]:
                    work={k:v["work"] for k,v in view["tasks"].items()}
                    print(json.dumps(work,indent=2),flush=True)
                    print(json.dumps(view["knowledge"],indent=2),flush=True)
                    print(json.dumps(reply["activity"][:3]),flush=True)
                    initial={k for k,t in work.items() if not t["depends"]}
                    if len(initial)<2 or not any(len(initial.intersection(t["depends"]))>=2 for t in work.values()):
                        raise RuntimeError("Expected parallel sections and their combined guide")
                    if not all(t["criteria"] for t in work.values()) or "bicycl" not in str(work).lower() or "accessib" not in str(work).lower():
                        raise RuntimeError("Missing sections or criteria")
                    if any("did not pass validation" in a["message"] for a in reply["activity"]):
                        raise RuntimeError("Model did not propose the final task graph")
                    print("The local planner decomposed an unstructured objective without a project pattern or explicit outline.")
                    return
                time.sleep(.5)
                continue
            if args.outline:
                if view["attempts"] or view["candidates"] or reply["bids"] or reply["accounts"]:
                    raise RuntimeError("The classifier must never implement a task")
                if any(a["error"] for a in reply["activity"]):
                    raise RuntimeError(str(reply["activity"][:3]))
                if view["tasks"] and not reply["jobs"]:
                    domains={t["work"]["domain"]:t for t in view["tasks"].values()}
                    if set(domains)!={"code","art","test"} or len(view["tasks"])!=3:
                        raise RuntimeError("Unexpected outline "+str(domains))
                    integration=domains["test"]["work"]
                    if (set(integration["depends"])!={domains["art"]["id"],domains["code"]["id"]} or
                            "The test exercises all three stations" not in integration["criteria"] or
                            sorted(reply["states"].values())!=["blocked","ready","ready"]):
                        raise RuntimeError("Incorrect ordering or criteria "+str(integration))
                    print("Local classifier created parallel code and art work, followed by an integration test.")
                    return
                time.sleep(.5)
                continue
            if args.pilot:
                if view["attempts"] or view["candidates"] or reply["bids"] or reply["accounts"]:
                    raise RuntimeError("Pilot must remain planning-only")
                if any(a["error"] for a in reply["activity"]):
                    raise RuntimeError(str(reply["activity"][:3]))
                if view["tasks"] and not reply["jobs"]:
                    for t in view["tasks"].values():
                        needs=t["work"]["needs"]
                        if needs["architecture"]!="x86_64" or not set(spec["toolchains"]).issubset(needs["tools"]):
                            raise RuntimeError("Planner omitted required tools or architecture")
                    steps=list(view["tasks"].values())
                    if sum(not t["work"]["depends"] for t in steps)<2 or not any(len(t["work"]["depends"])>=2 for t in steps):
                        raise RuntimeError("Missing independent work or integration dependencies")
                    if not view["objectives"][oid]["planned"] or not reply["waiting"]:
                        raise RuntimeError("Pilot needs a plan and visible routing constraints")
                    print("Read-only pilot planned",len(view["tasks"]),"tasks. Implementation, validation and publication did not run.")
                    return
                time.sleep(.5)
                continue
            if (view["tasks"] and not reply["bids"] and not reply["jobs"] and "ready" in current[1]
                    and not reply["blocked"] and not reply.get("work_retries")):
                stalled+=1
                if stalled>20:raise RuntimeError("No eligible worker for "+str([t["work"] for t in view["tasks"].values()]))
            else:stalled=0
            if any(a["error"] for a in reply["activity"]):
                raise RuntimeError(str(reply["activity"][:3]))
            for ident,c in view["candidates"].items():
                if reply["gates"][ident] in ["failed","rejected","stale"]:
                    continue
                if not c["validator"]:continue
                if not c["published"] and not (args.code and reply["gates"][ident]=="approved"):continue
                if len(c["reviews"])!=2 or any(a in c["authors"] for a in c["reviews"]):
                    raise RuntimeError("Review independence failed")
                result=node.rpc("evidence",project=p,object=c["artifact"])
                print(result["summary"],flush=True)
                print(list(c["reviews"].values()),flush=True)
                if args.code:
                    if args.boarding:
                        if ([item["path"] for item in result["changes"]]!=["boarding.py"]
                                or any((repo/name).read_bytes()!=(original/name).read_bytes() for name in ["boarding.py","check_boarding.py"])
                                or c["published"]):
                            raise RuntimeError("Unauthorized change or publication")
                    elif args.self_test:
                        if (c["published"] or [change["path"] for change in result["changes"]] != [target]
                                or git(repo, "diff", "HEAD", "--name-only") or git(repo, "status", "--porcelain")):
                            raise RuntimeError("The change escaped the test file or modified host inputs")
                        if [f["check"] for f in c["checks"]] != ["threads"]:
                            raise RuntimeError("Missing validation of the isolated thread budget")
                        detections = ["Detected rounding down", "Detected resuming too early", "Detected resuming too late"]
                        if args.self_project:
                            detections.append("Detected delayed activation")
                        for items in [c["checks"], *(v["reruns"] for v in c["reviews"].values())]:
                            proof=node.rpc("evidence",project=p,object=items[0]["proof"])
                            if (proof["version"]!=2 or proof["status"]!=0 or proof["artifact"]!=c["artifact"]
                                    or proof["stdout"].splitlines() != detections):
                                raise RuntimeError("A validator did not detect every deliberate regression")
                    elif args.large:
                        if [item["path"] for item in result["changes"]]!=["src/lib.rs"] or c["published"]:
                            raise RuntimeError("Wrong change scope")
                        content=base64.b64decode(result["changes"][0]["data"],validate=True).decode()
                        if not content.startswith(prefix+function.splitlines()[0]) or not content.endswith(suffix):
                            raise RuntimeError("Edited outside the selected function")
                        if (repo/"src/lib.rs").read_text()!=prefix+function+suffix:
                            raise RuntimeError("Host input was changed")
                    elif (repo/files[0]).read_text()!="echo uptown\n" or c["published"]:
                        raise RuntimeError("Original repository changed")
                    if args.multi and ((repo/files[1]).read_text()!="uptown\n" or
                            {item["path"] for item in result["changes"]}!=set(files)):
                        raise RuntimeError("Multi-file change was incomplete or host inputs changed")
                    if not all(f["passed"] for f in c["checks"]):raise RuntimeError("Failed test")
                    if not all(v["approve"] for v in c["reviews"].values()):raise RuntimeError("Review rejected")
                    proofs={f["proof"] for f in c["checks"]}
                    for vote in c["reviews"].values():
                        if [item["check"] for item in vote["reruns"]]!=["threads" if args.self_test else "boarding" if args.boarding else "seats" if args.large else "destination"]:
                            raise RuntimeError("No independent reproduction")
                        proof=vote["reruns"][0]["proof"]
                        record=node.rpc("evidence",project=p,object=proof)
                        if record["reviewer"]!=vote["reviewer"] or record["artifact"]!=c["artifact"] or record["status"]!=0 or proof in proofs:
                            raise RuntimeError("Unverified review evidence")
                        proofs.add(proof)
                    if args.measured:
                        check_measurements(node,p,oid,reply,ident,result)
                    patch=root/"proposal.patch"
                    subprocess.run(cli+["patch",p,ident,spec["repos"][0]["name"],patch],cwd=root,check=True)
                    git(repo,"apply","--check",str(patch))
                    if args.boarding:
                        if "can_board" not in patch.read_text() or "check_boarding.py" in patch.read_text():raise RuntimeError("Missing or unsafe boarding change")
                        print(patch.read_text()[:1200],flush=True)
                    elif args.self_test:
                        print(patch.read_text()[:1800],flush=True)
                        print(f"Kithrail regression proposal passed the real module and detected {len(detections)} mutants in three VMs.",flush=True)
                    elif args.large:
                        if "saturating_sub" not in patch.read_text():raise RuntimeError("Missing saturating subtraction")
                        print("Verified scoped Rust edit in",len(content.encode()),"bytes of source. All surrounding bytes intact.",flush=True)
                    elif "downtown" not in patch.read_text():raise RuntimeError("Missing change in patch")
                    output=root/"candidate.json"
                    subprocess.run(cli+["export",p,c["artifact"],output],cwd=root,check=True)
                    if output.stat().st_mode & 0o077 or json.loads(output.read_text())!=result:
                        raise RuntimeError("Unexpected candidate export")
                    if args.boarding:
                        complete_exercise(root,node,cli,p,ident,c["task"],original)
                        if args.provider_trial:
                            check_provider_trial(node.rpc("status",project=p),roles)
                    elif args.check_adoption:
                        check_self_adoption(root,node,p,ident,c["task"],patch,
                                            spec["repos"][0]["revision"],target,detections)
                    else:
                        print("Isolated code change passed the required check and two model reviews. Proposal only.")
                else:
                    if not all(w in result["summary"].lower() for w in ["station","train"]):
                        raise RuntimeError("Invalid model content")
                    print("Document accepted after independent model reviews.")
                return
            if any(t["question"] for t in view["tasks"].values()):raise RuntimeError("Needs input")
            time.sleep(.5)
        raise RuntimeError("No verified result before timeout")
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:proc.wait(timeout=17)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for arg in ["daemon","vm","worker","image","weights"]:
        parser.add_argument("--"+arg,type=Path,required=True)
    from verify_install import add_activity_option
    add_activity_option(parser)
    parser.add_argument("--timeout",type=int,help="Overall work deadline, including idle time")
    parser.add_argument("--code",action="store_true")
    parser.add_argument("--measured",action="store_true",
                        help="Verify an objective's 32-byte limit against a script edit and three guest measurements")
    projects=parser.add_mutually_exclusive_group()
    projects.add_argument("--self-test",action="store_true",help="Propose assertions against a real Kithrail module in disposable Git")
    projects.add_argument("--self-project",action="store_true",help="Use the current Kithrail commit from local Git and propose the entire missing test file")
    parser.add_argument("--check-adoption",action="store_true",
                        help="With --self-project, test commit confirmation and a fresh baseline in disposable Git")
    projects.add_argument("--boarding",action="store_true",help="Fix a failing Python assertion in the built-in example")
    projects.add_argument("--provider-trial",action="store_true",
                          help="Allow hosted services in the paused example, then use local workers only without any account")
    parser.add_argument("--large",action="store_true",help="Fix and test one named function inside a large Rust source file")
    parser.add_argument("--nested",action="store_true",help="Edit two files by name inside a directory with a similar third file and a project instruction")
    parser.add_argument("--multi",action="store_true",help="Include both a script and its passenger display in the code exercise")
    parser.add_argument("--pilot",type=Path,help="Plan a synthetic objective against both pinned game roots, read-only")
    parser.add_argument("--broad",action="store_true",help="Use Qwen3 4B to plan a new multi-part objective without a pattern or outline")
    parser.add_argument("--outline",action="store_true",help="Plan a generic multi-step request with the bundled local classifier")
    parser.add_argument("--gpu",action="store_true",help="Opt into the worker's compiled GPU backend for this test")
    parser.add_argument("--manual-plan",action="store_true",help="Skip automatic task classification in the code exercise")
    args=parser.parse_args()
    if args.provider_trial:args.boarding=True
    if args.check_adoption and not args.self_project:
        parser.error("--check-adoption requires --self-project")
    if args.timeout is None:
        args.timeout = (1200 if args.self_project else 480) + (0 if args.while_active else 600)
    if args.measured:
        if args.self_project or args.self_test or args.boarding or args.large or args.multi or args.nested:
            parser.error("Choose the measured script exercise alone")
        args.code=True
    if args.self_project:args.self_test=True
    if args.self_test and (args.multi or args.nested or args.boarding or args.large or args.outline or args.broad or args.pilot):
        parser.error("Choose the Kithrail regression exercise alone")
    if args.self_test:args.code=True
    if args.large and (args.multi or args.nested or args.manual_plan or args.boarding):parser.error("Choose the large file exercise alone")
    if args.large:args.code=True
    if args.nested:args.multi=True
    if args.boarding and (args.multi or args.manual_plan):parser.error("Choose the automatic boarding exercise alone")
    if args.multi or args.boarding:args.code=True
    if sum(map(bool,[args.code,args.pilot,args.outline,args.broad]))>1:parser.error("Choose one test scenario")
    with tempfile.TemporaryDirectory(prefix="kr-real-") as work:
        test(args,Path(work).resolve())


if __name__=="__main__":
    main()
