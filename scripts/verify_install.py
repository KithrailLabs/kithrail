#!/usr/bin/env python3
"""Test a packaged installation with a new private profile and no real accounts."""
import argparse
import json
import os
import re
import secrets
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def profile_schema(release):
    """Identify the original database even when an upgrade skips releases."""
    version = tuple(map(int, release.split(".")))
    for first, schema in (((0, 1, 16), 7), ((0, 1, 15), 6), ((0, 1, 14), 5), ((0, 1, 1), 4)):
        if version >= first:
            return schema
    return 3


def verify_reward_choice(initial, rpc, *, decline_only=False):
    """Choose ordinary work on a new, disposable profile without any wallet."""
    if initial.get("rewards") != {"state": "unanswered"}:
        raise RuntimeError("Fresh profile did not ask about KITH rewards")
    if decline_only and (initial["projects"] or initial["accounts"] or initial["jobs"]
                         or initial["contribution"]["enabled"]):
        raise RuntimeError("Expected an unused temporary profile before answering")
    actions = [("status", "unanswered")]
    if not decline_only:
        actions.append(("enable", "enabled"))
    actions.extend([("disable", "disabled"), ("status", "disabled")])
    for action, state in actions:
        expected = {"state": state}
        if rpc("rewards", request={"action": action}) != expected:
            raise RuntimeError("Unexpected local reward choice or wallet association")
        after = rpc("status")
        if after.get("rewards") != expected or any(
                after[key] != initial[key] for key in
                ("device", "projects", "accounts", "jobs", "network", "contribution")):
            raise RuntimeError("Reward choice changed work, accounts or node permissions")


def verify_wallet_free(status):
    if status.get("rewards") != {"state": "disabled"}:
        raise RuntimeError("The temporary node lost its wallet-free choice")


def add_activity_option(parser):
    parser.add_argument("--while-active", action="store_true",
                        help="Allow local test generation while using this computer. Power and load limits still apply.")


def draft_session(with_draft, while_active):
    """Pass only this login's ID to the Linux idle monitor, never an idle decision."""
    if sys.platform != "linux" or not with_draft or while_active:
        return {}
    # An inherited ID can outlive a login (for example in a user service).
    # Ask logind about the caller without inheriting session or bus variables.
    session = os.environ.get("XDG_SESSION_ID", "")
    if re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,63}", session):
        try:
            current = subprocess.check_output(
                ["/usr/bin/loginctl", "show-session", "self", "-p", "Id"],
                env={}, stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=2)
        except (OSError, subprocess.SubprocessError):
            current = b""
        if current.splitlines() == [b"Id=" + session.encode("ascii")]:
            return {"XDG_SESSION_ID": session}
    raise RuntimeError(
        "Linux draft verification needs the current login session for idle checks. "
        "Run from that session or omit --draft and --crash-worker. "
        "Use --while-active only with explicit permission to generate during use.")


def draft_enrollment(daemon, project, spec, while_active):
    args = [daemon, "enroll", project, "--spec", spec, "--worker", "qwen3-0.6b-q8=classify,draft", "--validate"]
    if while_active:
        args.append("--while-active")
    return args


def verify_limits(before, after, while_active):
    # Use the fresh node's own thresholds. Tests must not grant additional
    # battery, thermal or load headroom on a shared computer.
    expected = dict(before, enabled=True)
    if while_active:
        expected["idle_seconds"] = 0
    if after != expected or (not while_active and (after["headless"] or after["idle_seconds"] <= 0)):
        raise RuntimeError("Unexpected contribution limits in the test profile")


def baseline_hold(state):
    """Check the configured VM and reserve throughout the quiet interval."""
    health = state["health"]
    rules = state["contribution"]
    guest_mib = state["resource_limits"]["guest"]["memory_mib"]
    if type(guest_mib) is not int or guest_mib <= 0:
        raise RuntimeError("Missing guest memory requirement")
    if not health["total_mib"]:
        return "Waiting for first system reading"
    if health.get("memory_pressure") or health.get("memory_retry_secs") or (
            health["free_mib"] < rules["min_free_mib"] + guest_mib):
        return "Waiting for memory pressure to clear"
    # A local model's idle check can mask a CPU cooldown. Observe the guest
    # signal as well. A manual baseline has no idle requirement.
    for hold in (state["automatic_guest_blocked"], state["blocked"]):
        if hold not in (None, "Contributions paused", "Waiting for inactivity"):
            return hold
    if health["hot"] or (rules["max_cpu_percent"] < 100 and health["cpu_pct"] >= rules["max_cpu_percent"]):
        return "Waiting for operating limits"
    return None


def wait_for_capacity(rpc, project=None, *, timeout=240, diagnostic=None):
    """Wait for a real quiet interval after hashing the model and VM files."""
    quiet = None
    last = None
    deadline = time.monotonic()+timeout
    while time.monotonic()<deadline:
        state = rpc("status",project=project)
        if diagnostic and "diagnostic_wait" in state:
            reason = "Setup in progress" if state.get("installation") else state["diagnostic_wait"][diagnostic]
        else:
            reason = baseline_hold(state)
        if reason is None:
            if quiet is None:
                quiet = time.monotonic()
            if time.monotonic()-quiet>=15:
                return state
        else:
            quiet = None
            if last != reason:
                print(reason,flush=True)
        last = reason
        time.sleep(1)
    raise RuntimeError("No continuous 15-second capacity window for the VM test")


def hardware_diagnostic(rpc, diagnostic, command, output, check_cleanup):
    """A CPU spike can interrupt a previously admitted guest. Start from zero on retry."""
    transient = {"Error: Hardware test interrupted · CPU limit",
                 "Error: Hardware test unavailable · CPU limit"}
    for attempt in range(3):
        wait_for_capacity(rpc, diagnostic=diagnostic)
        try:
            raw = output(command, timeout=240, stderr=subprocess.PIPE)
        except subprocess.CalledProcessError as exc:
            # Refuse a partial report, mixed diagnostics, owner cancellation,
            # unknown errors and any change to the disposable profile.
            message = (exc.stderr or "").strip()
            if exc.returncode != 1 or (exc.stdout or "").strip() or message not in transient or attempt == 2:
                if message:
                    print(message, file=sys.stderr)
                raise
            check_cleanup()
            print(f"CPU limit interrupted the {diagnostic} check. Waiting before attempt {attempt+2} of 3.",
                  flush=True)
            continue
        return json.loads(raw)


def baseline(rpc,scratch,initial,interrupt=None):
    """Exercise VM defaults before any model has been granted project access."""
    repo=scratch/"fixture"
    repo.mkdir()
    git=["/usr/bin/git","-c","core.hooksPath=/dev/null","-c","commit.gpgSign=false",
         "-c","user.name=Test","-c","user.email=test@example.invalid"]
    def run(*args):
        subprocess.run(git+list(args),cwd=repo,env={"PATH":"/usr/bin:/bin","GIT_CONFIG_NOSYSTEM":"1",
                       "HOME":str(scratch)},stdin=subprocess.DEVNULL,check=True)
    run("init","-q","-b","main")
    # Both files are synthetic. One is outside the checkout and one is part
    # of the same commit but outside the signed input selection. Only test.py
    # may reach the guest, even when the VM is restarted during this check.
    host = scratch/"another-project"
    host.mkdir()
    outside = host/"host-only.txt"
    excluded = repo/"not-selected.txt"
    canary = secrets.token_hex(32)
    for path in (outside, excluded):
        path.write_text(canary)
    probe = f"""import os
if os.geteuid() != 1000 or sorted(os.listdir('/sys/class/net')) != ['lo']:
    raise SystemExit('Expected a non-root guest with loopback only')
if any(name in os.environ for name in ('KITHRAIL_TEST_HOST_ONLY', 'KITHRAIL_HOME', 'KITHRAIL_KEY_FILE')):
    raise SystemExit('Unexpected host environment')
if (os.path.lexists({str(outside)!r}) or os.path.lexists('../another-project')
        or os.path.lexists('not-selected.txt') or os.path.lexists('.git')):
    raise SystemExit('Unexpected input outside the selection')
"""
    if interrupt:
        probe += ("import time\nwith open('/tmp/kithrail-unique-run', 'x') as f: f.write('temporary')\n"
                  "time.sleep(15)\n")
    # Only this unpredictable suffix can prove that actual output entered
    # a shared record. The signed check includes the expected text by design.
    marker=secrets.token_hex(16)
    private_output="from pinned input/"+marker
    (repo/"test.py").write_text(probe+f"print('{private_output}')\n")
    run("add","test.py",excluded.name)
    run("commit","-qm","Test input")
    (repo/"test.py").write_text("raise SystemExit(1)\n")
    meta=rpc("inspect_repository",root=str(repo))
    source={k:meta[k] for k in ("branch","revision","remote","name")}
    source.update(inputs=["test.py"],writable=["test.py"])
    policy=dict(version=1,name="First checkout",vision="An isolated fixture",allowed_providers=["local"],
                repos=[source],checks=[dict(name="python",repo=source["name"],argv=["python3","test.py"]),
                                       dict(name="missing",repo=source["name"],argv=["missing-guest-program"])])
    if interrupt:
        policy["checks"].insert(0,dict(name="ready",repo=source["name"],argv=["sh","-ec","echo before-interruption"]))
    params={"root":str(repo),"spec":policy}
    if initial.get("release","0.1.0")!="0.1.0":
        source["writable"]=[]
        policy["protected_paths"]=[source["name"]+"/test.py"]
        # Deliberately disagree at column 18. A successful process alone
        # cannot satisfy this signed check. The preceding crash probe matches.
        policy["checks"][-2]["expected_stdout"]="from pinned input-expected"
        if interrupt:
            policy["checks"][0]["expected_stdout"]="before-interruption"
        page=rpc("preview_repository",filter={},**params)
        if (len(page["entries"])!=1 or not page["entries"][0]["protected"] or page["writable"]
                or rpc("status")["projects"]!=initial["projects"]):
            raise RuntimeError("File access preview changed state or missed a protected test")
        params["expected"]=page["expected"]
    p=rpc("import_repository",**params)["project"]
    options=initial["resource_limits"]
    options["guest"]["memory_mib"]=512
    settings=dict(initial["contribution"],enabled=True)
    rpc("contribute",settings=settings,limits=options,expected=initial["limits_hash"])
    current=wait_for_capacity(rpc,p)
    if current["bindings"] or current["vm"]:
        raise RuntimeError("Baseline must start without model or VM configuration")
    rpc("baseline",project=p)
    if interrupt:
        # Crash *during* a real check, when a bridge can be blocked reading
        # from the guest. A missing tool or a boot failure cannot pass this.
        for _ in range(300):
            current=rpc("status",project=p)
            if not current["jobs"]:
                report = current.get("baseline") or {}
                error = report.get("failure") or current.get("blocked") or "no diagnostic available"
                raise RuntimeError(f"Baseline ended before interruption during {report.get('phase')}. "
                                   f"Saved {len(report.get('checks', []))} checks. {error}")
            progress=current["jobs"][0].get("progress") or {}
            if progress.get("step")=="Running check 2 of 3":
                meter=progress.get("transfer") or {}
                if (not meter.get("last_transfer") or not 0 < meter["used"] <= meter["limit"]
                        or meter["used"] < current["baseline"]["transfer"]["used"]):
                    raise RuntimeError("Live VM transfer usage disagreed with a baseline checkpoint")
                time.sleep(1)
                interrupt(p)
                break
            time.sleep(.15)
        else:
            raise RuntimeError("Baseline never reached the slow second check")
        wait_for_capacity(rpc,p)
        rpc("baseline",project=p)
    for _ in range(220):
        current=rpc("status",project=p)
        report=current["baseline"]
        if report and not current["jobs"]:
            if report["failure"] or report["passed"] or [c["status"] for c in report["checks"]]!=([0,0,127] if interrupt else [0,127]):
                raise RuntimeError(f"Wrong baseline result {report}")
            if private_output not in report["checks"][-2]["output"] or "missing-guest-program" not in report["checks"][-1]["output"]:
                raise RuntimeError(f"Wrong guest programs {report}")
            if "expected_stdout" in policy["checks"][-2]:
                result=report["checks"][-2]
                if result["passed"] or "line 1, column 18" not in (result["problem"] or ""):
                    raise RuntimeError("Successful exit masked a failed output comparison")
                if interrupt and not report["checks"][0]["passed"]:
                    raise RuntimeError("Matching standard output failed after restart")
            if interrupt and (report["phase"] is not None or not report["transfer"]["used"] or report["checks"][0]["output"]!="before-interruption"):
                raise RuntimeError("Baseline did not restart cleanly")
            if (repo/"test.py").read_text()!="raise SystemExit(1)\n" or current["view"]["candidates"]:
                raise RuntimeError("Host or review state changed")
            if (any(path.read_text()!=canary for path in (excluded, outside))
                    or canary in json.dumps(current)):
                raise RuntimeError("Unexpected access to a file outside the input selection")
            print("Guest saw only loopback and no host markers, profile variables or excluded file",flush=True)
            if current.get("release","0.1.0") != "0.1.0":
                title="Diagnose a required tool on the pinned revision"
                result=rpc("objective",project=p,title=title,
                           from_baseline=dict(check="missing",expected=current["baseline_key"]))
                view=rpc("status",project=p)["view"]
                if view["objectives"][result["objective"]]["title"] != title or view["candidates"]:
                    raise RuntimeError("An edit changed the objective text or created a candidate")
                shared=json.dumps(view)
                if marker in shared or current["baseline_key"] in shared:
                    raise RuntimeError("Local check output or its draft key entered the project")
                print("Submitted an editable objective without copying local check output",flush=True)
            print("Bundled development tools passed the first-use baseline, missing guest binary blocked as expected",flush=True)
            rpc("stop_local")
            return
        time.sleep(.25)
    raise RuntimeError("Baseline check timed out")


def verify_graphics(result, arch, blender):
    """Check the CLI evidence without accepting a screenshot as a substitute."""
    if result.get("arch") != arch or "preview" in result:
        raise RuntimeError("Unexpected graphics host or inline screenshot")
    bounds = {"memory_mib": (1, 1536), "disk_mib": (1, 256), "triangles": (1380, 1380),
              "colors": (9, 9), "roof_pixels": (10001, 700*233), "wall_pixels": (6001, 490*188)}
    if blender:
        bounds["changed_pixels"] = (0, 655)
    elif result.get("changed_pixels", "missing") is not None:
        raise RuntimeError("Godot alone cannot attest to an export comparison")
    for field, (low, high) in bounds.items():
        value = result.get(field)
        if type(value) is not int or not low <= value <= high:
            raise RuntimeError(f"Unexpected graphics test value for {field}")
    digest = result.get("png_blake3")
    if not isinstance(digest, str) or not re.fullmatch("[0-9a-f]{64}", digest):
        raise RuntimeError("Missing screenshot digest")


def verify(package, scratch, check_desktop, with_draft, with_baseline, with_guest=False, crash_guest=False, crash_worker=False, upgrade_to=None, while_active=False, graphics=None):
    if (crash_guest or crash_worker) and check_desktop:
        raise ValueError("Crash testing requires the private headless daemon")
    apple=sys.platform=="darwin"
    binaries=package/"Contents/MacOS" if apple else package/"bin"
    daemon=binaries/"kithraild"
    gui=binaries/("Kithrail" if apple else "kithrail-desktop")
    home=scratch/"node"
    env={key:os.environ[key] for key in ["PATH","DISPLAY","WAYLAND_DISPLAY","XDG_RUNTIME_DIR","USER"] if key in os.environ}
    env.update(draft_session(with_draft, while_active))
    env.update(KITHRAIL_KEY_FILE=str(scratch/"key"),KITHRAIL_HOME=str(home),HOME=str(scratch),
               KITHRAIL_TEST_HOST_ONLY=secrets.token_hex(32),
               CFFIXED_USER_HOME=str(scratch),TMPDIR=str(scratch),XDG_CACHE_HOME=str(scratch/"cache"),
               XDG_CONFIG_HOME=str(scratch/"config"),XDG_DATA_HOME=str(scratch/"data"))
    def output(command,timeout=20,**kwargs):
        return subprocess.check_output(command,timeout=timeout,env=env,cwd=scratch,text=True,**kwargs)
    def rpc(op,**props):
        return json.loads(output([daemon,"request","-"],timeout=180 if op in ("relocate","setup_environment") else 20,
                                 input=json.dumps(dict(op=op,**props))))
    inventory=json.loads(output([daemon,"doctor","--verify"],timeout=240))
    if home.exists() or (scratch/"key").exists():
        raise RuntimeError("Inspection must not initialize an identity or profile")
    if not inventory["vm_helper"] or not inventory["model_worker"]:
        raise RuntimeError("Missing packaged worker or VM helper")
    if apple or with_baseline or with_draft or with_guest or crash_guest or graphics:
        if not inventory["image_present"] or not inventory["host_present"]:
            raise RuntimeError(f"Image verification failed {inventory}")
    if with_draft and not inventory["sandbox"]:
        raise RuntimeError("Missing model sandbox")
    models={m["name"]:m["state"] for m in inventory["models"]}
    if "invalid" in models.values() or (with_draft and models["qwen3-0.6b-q8"]!="verified"):
        raise RuntimeError(f"Model verification failed {models}")
    print("Preflight verified installed components without opening a profile",models,flush=True)
    child=None
    def start():
        nonlocal child
        started = time.monotonic()
        child=subprocess.Popen([daemon,"serve","--offline"],cwd=scratch,env=env)
        try:
            # Match the dashboard's allowance for encrypted backup and replay.
            while time.monotonic() - started < 90:
                if child.poll() is not None:
                    raise RuntimeError(f"Startup failed with exit code {child.returncode}")
                if (home/"control.sock").is_socket():
                    # A stale socket can outlive a killed server.
                    try:
                        output([daemon,"request","-"],input='{"op":"status"}',stderr=subprocess.DEVNULL)
                        print(f"Disposable daemon ready in {time.monotonic()-started:.2f}s",flush=True)
                        return
                    except subprocess.CalledProcessError:
                        pass
                time.sleep(.05)
            raise RuntimeError("Disposable daemon failed to open the profile in 90 seconds")
        except BaseException:
            # Never obscure a startup error with a second shutdown timeout.
            if child.poll() is None:
                child.kill()
            child.wait(timeout=5)
            child=None
            raise

    def interrupt(project):
        assert child and child.poll() is None
        jobs=rpc("status",project=project)["jobs"]
        if len(jobs)!=1 or (jobs[0].get("progress") or {}).get("step")!="Running check 2 of 3":
            raise RuntimeError("The VM did not stay in the expected check")
        dirs=list((home/"guests").glob("kithrail-vm-*"))
        if len(dirs)!=1 or not (dirs[0]/"lease").is_file() or (apple and not (dirs[0]/"writable.raw").is_file()):
            raise RuntimeError("Cannot identify the active private VM")
        elapsed=restart_after_loss("kithrail-vm","private check")
        state=rpc("status",project=project)
        partial=state["baseline"]
        if (not partial or partial["passed"] or not partial["failure"] or partial["phase"]!="check 2 of 3 · python"
                or [c["name"] for c in partial["checks"]]!=["ready"] or not partial["checks"][0]["passed"]
                or partial["checks"][0]["output"]!="before-interruption" or not partial["transfer"]["used"]
                or partial["transfer"]["used"]>partial["transfer"]["limit"]):
            raise RuntimeError("Interrupted baseline did not preserve only the completed diagnostic check")
        if (state["jobs"] or state["view"]["candidates"] or dirs[0].exists()
                or state["network"] or state["bindings"]):
            raise RuntimeError("Incomplete check or guest survived crash recovery")
        print(f"Bridge exited in {elapsed:.2f}s. Restart reclaimed the guest and preserved the first diagnostic check without accepting partial results.",flush=True)

    def shutdown():
        if (not child or child.poll() is None) and (home/"control.sock").exists():
            try:
                rpc("shutdown")
            except (OSError,subprocess.SubprocessError):
                pass
            for _ in range(160):
                if not (home/"control.sock").exists():break
                time.sleep(.1)
        if child:
            try:
                child.wait(timeout=10)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
                raise RuntimeError("Test daemon did not stop gracefully")

    def verify_recovery(project):
        nonlocal daemon,home
        # Validation commits the evidence before closing its private guest.
        # Stop must disable dispatch immediately. Allow up to ten seconds for
        # that existing job and its scratch storage to drain.
        end=time.monotonic()+10
        while True:
            original=rpc("status",project=project)
            if original["contribution"]["enabled"]:
                raise RuntimeError("New dispatch still enabled after stop")
            if not original["jobs"] and not list((home/"guests").glob("kithrail-vm-*")):
                break
            if time.monotonic()>=end:
                raise RuntimeError("Test jobs or private disks survived stop for ten seconds")
            time.sleep(.05)
        history=None
        if upgrade_to and "decision_count" in original:
            sys.path.insert(0, str(Path(__file__).resolve().parent))
            from types import SimpleNamespace
            from soak import full_history
            # Exercise older decisions outside the status preview. A comparison
            # of just the visible page cannot verify a migration or restore.
            expected=original["decision_count"]+72
            for i in range(72):
                rpc("note",project=project,note=dict(title=f"Recovery fixture {i}",
                    text=f"Retain checkpoint {i} on the pinned branch.",evidence=[],links=[],
                    alternatives=["Skip this checkpoint"]))
            original=rpc("status",project=project)
            if len(original["view"]["knowledge"])>=expected:
                raise RuntimeError("The migration fixture did not reach the next history page")
            history=full_history(SimpleNamespace(rpc=rpc),project,expected)

        def verify_history(stage):
            if history is not None:
                if full_history(SimpleNamespace(rpc=rpc),project,expected)!=history:
                    raise RuntimeError(f"Decision contents, IDs or order changed after {stage}")
                print(f"All {expected} decisions matched after {stage}",flush=True)

        grants=rpc("settings")
        if "rewards" in initial and original.get("rewards") != {"state":"disabled"}:
            raise RuntimeError("Ordinary project work lost the saved reward opt-out")
        backup=scratch/"saved.kithrail"
        rpc("backup",path=str(backup))
        if b"Test railway" in backup.read_bytes():
            raise RuntimeError("Found project title in backup plaintext")
        shutdown()
        if upgrade_to:
            old=daemon
            daemon=upgrade_to/("Contents/MacOS" if apple else "bin")/"kithraild"
            start()
            current=rpc("status",project=project)
            verify_history("upgrade")
            if current.get("rewards") != original.get("rewards", {"state":"unanswered"}):
                raise RuntimeError("Upgrade changed reward consent")
            prior = output([old,"--version"]).strip().removeprefix("kithraild ")
            # The pre-0.1.1 profile predates schema 4. Upgrading directly
            # through multiple schemas must still make only one rollback copy.
            target = profile_schema(current["release"])
            if profile_schema(prior) < target:
                copy=current.get("upgrade_backup")
                files=list(home.glob("before-v*-*.kithrail-db"))
                if (not copy or len(files)!=1 or files[0].name!=copy["name"]
                        or not copy["name"].startswith(f"before-v{target}-")
                        or not 0 < copy["previous_schema"] < target
                        or copy["previous_schema"] != profile_schema(prior)):
                    raise RuntimeError("The migration did not create one pre-upgrade backup")
                if copy["bytes"]!=files[0].stat().st_size or files[0].stat().st_mode&0o077:
                    raise RuntimeError("Unsafe pre-upgrade backup")
                check=json.loads(output([old,"verify-backup",files[0]],timeout=90))
                if (not check["verified"] or check["installed"] or project not in check["projects"]
                        or check["device"]!=original["device"]["id"]):
                    raise RuntimeError("The older daemon could not verify the migration snapshot")
                print("Older daemon verified the automatic encrypted copy at its original schema",flush=True)
            reopened=rpc("settings")
            for key in ("bindings","projects","vm","contribution"):
                if reopened[key]!=grants[key]:
                    raise RuntimeError(f"Reopening the earlier profile changed the persisted {key}")
            for key in ("device","view","policy","gates","contribution","resource_limits"):
                if current[key]!=original[key]:
                    raise RuntimeError(f"Reopening the earlier profile changed {key}")
            # A stopped provider process cannot carry live telemetry across a restart.
            before={b["id"]:b for b in original["bindings"]}
            after={b["id"]:b for b in current["bindings"]}
            if set(before)!=set(after):
                raise RuntimeError("Changed provider connections across an upgrade")
            for agent,binding in before.items():
                fields={k for k in set(binding)|set(after[agent]) if binding.get(k)!=after[agent].get(k)}
                if fields:
                    print("Binding fields changed on restart",sorted(fields),flush=True)
                    if fields-{"load_ms","available","retry_threads","retry_at"}:
                        raise RuntimeError("Persistent provider fields changed on restart")
            if current["network"] or current["jobs"]:
                raise RuntimeError("Upgrade enabled the test profile")
            print("New build reopened previous profile with the same identity, grants, project and gates",flush=True)
            if current["vm"] and upgrade_to!=package:
                change=current.get("relocation")
                if not change or Path(change["from"])!=package or Path(change["to"])!=upgrade_to:
                    raise RuntimeError("Upgrade did not surface the previous installation")
                pending=json.loads(output([daemon,"relocate"]))["change"]
                if pending!=change:
                    raise RuntimeError("The CLI and dashboard disagree on the installation")
                for command in ([daemon,"relocate","--confirm","wrong"],[daemon,"check-guest"]):
                    reply=subprocess.run(command,timeout=30,env=env,cwd=scratch,capture_output=True)
                    if not reply.returncode or rpc("status",project=project)["relocation"]!=change:
                        raise RuntimeError("A stale request or VM check bypassed the pending move")
                switched=json.loads(output([daemon,"relocate","--confirm",change["id"]],timeout=180))
                if switched.get("updated")!=True:
                    raise RuntimeError("The new installation could not be selected")
                shutdown()
                start()
                moved=rpc("status",project=project)
                verify_history("relocation and restart")
                for key in ("device","view","policy","gates","contribution","resource_limits"):
                    if moved[key]!=original[key]:
                        raise RuntimeError(f"Relocation changed {key}")
                if moved.get("upgrade_backup")!=current.get("upgrade_backup"):
                    raise RuntimeError("The upgrade copy changed across a second restart")
                if moved["relocation"] or moved["jobs"] or moved["network"]:
                    raise RuntimeError("Relocation did not remain paused or did not persist")
                configured=rpc("settings")
                if Path(configured["vm"]["helper"])!=daemon.with_name("kithrail-vm"):
                    raise RuntimeError("VM helper still points to an earlier installation")
                if str(package)+"/" in json.dumps(configured):
                    raise RuntimeError("Previous installation paths survived relocation")
                print("Verified and moved configured helpers to the new installation, still paused after restart",flush=True)
            shutdown()
        home=scratch/"restored"
        env["KITHRAIL_HOME"]=str(home)
        for mode in ("verify-backup","restore"):
            info=json.loads(output([daemon,mode,backup],timeout=90))
            if (not info["verified"] or info["installed"]!=(mode=="restore") or
                    info["device"]!=original["device"]["id"] or project not in info["projects"] or
                    info["execution"]!="disabled" or not info["requires_enrollment"]):
                raise RuntimeError(f"Unexpected recovery outcome {info}")
        start()
        recovered=rpc("status",project=project)
        verify_history("backup restore")
        if recovered.get("upgrade_backup") or list(home.glob("before-v*-*.kithrail-db")):
            raise RuntimeError("Restore must not create or advertise a migration copy")
        if (recovered["network"] or recovered["jobs"] or recovered["contribution"]["enabled"]
                or recovered["bindings"] or recovered["vm"] or recovered["accounts"]):
            raise RuntimeError("Backup re-enabled private worker grants")
        if recovered.get("rewards") != {"state":"unanswered"}:
            raise RuntimeError("Restored profile inherited local reward consent")
        for key in ("device","view","policy","gates"):
            if recovered[key]!=original[key]:
                raise RuntimeError(f"Restoring the encrypted backup changed {key}")
        for item in recovered["view"]["candidates"].values():
            if not rpc("evidence",project=project,object=item["artifact"])["summary"]:
                raise RuntimeError("Restored evidence is missing")
        print("Verified encrypted recovery with evidence intact and execution disabled",flush=True)

    def restart_after_loss(helper,description):
        assert child and child.poll() is None
        pid=int(output(["pgrep","-P",str(child.pid),"-x",helper]).strip())
        print(f"Interrupting temporary daemon during {description}",flush=True)
        begin=time.monotonic()
        child.kill()
        child.wait(timeout=5)
        while True:
            try:
                os.kill(pid,0)  # Existence check only. Never signal an unknown process.
            except ProcessLookupError:
                break
            if time.monotonic()-begin>=8:
                raise RuntimeError(f"{helper} outlived its controller for eight seconds")
            time.sleep(.05)
        elapsed=time.monotonic()-begin
        start()
        return elapsed

    try:
        if check_desktop:
            log=output([gui,"--verify-desktop"],timeout=45)
            if "Kithrail dashboard connected" not in log:
                raise RuntimeError("Native dashboard did not confirm a live snapshot")
            if (apple and inventory.get("version") not in ("0.1.0","0.1.1") and
                    "Verified hidden and unfocused dashboard" not in log):
                raise RuntimeError("Desktop verification did not confirm a background window")
            print(log.strip(),flush=True)
        else:
            start()
        initial=rpc("status")
        quick=rpc("doctor")
        if quick["verify"] or quick["guest_tools"]!=inventory["guest_tools"] or quick["image_present"]!=inventory["image_present"]:
            raise RuntimeError("Dashboard inventory and command-line preflight differ")
        if initial["network"] or initial["projects"] or initial["contribution"]["enabled"]:
            raise RuntimeError("Unexpected initial profile")
        if "rewards" in initial or not upgrade_to:
            verify_reward_choice(initial, rpc)
            print("Fresh reward choice stayed offline and disabled without a wallet",flush=True)
        def check_cleanup():
            after=rpc("status")
            if (after.get("installation") or after["projects"] or after["jobs"]
                    or after["network"] or after["accounts"]
                    or after["contribution"]!=initial["contribution"]
                    or list((home/"guests").glob("kithrail-vm-*"))):
                raise RuntimeError("Guest diagnostic changed local settings or left work behind")
        if with_guest:
            test=hardware_diagnostic(rpc,"guest",[daemon,"check-guest"],output,check_cleanup)
            if test["arch"]!=inventory["arch"] or len(test["boot_millis"])!=2:
                raise RuntimeError("Expected two native guests")
            check_cleanup()
            print("Two private guests passed before enrollment",test,flush=True)
        if graphics:
            tools=inventory["guest_tools"]
            blender=graphics=="blender"
            if tools.get("godot")!="4.7.2-standard" or tools.get("display")!="xvfb-software":
                raise RuntimeError("Graphics verification requires a package built with --game")
            if blender and (inventory["arch"]!="x86_64" or tools.get("blender")!="5.1.2"):
                raise RuntimeError("Blender verification requires the Linux x86-64 --blender package")
            command=[daemon,"check-graphics"]+(["--blender"] if blender else [])
            result=hardware_diagnostic(rpc,"graphics",command,output,check_cleanup)
            verify_graphics(result,inventory["arch"],blender)
            check_cleanup()
            print("Private graphics test passed before enrollment",result,flush=True)
        if with_baseline or crash_guest:baseline(rpc,scratch,initial,interrupt if crash_guest else None)
        project=rpc("create",spec={"version":1,"name":"Test railway","vision":"A railway across a small valley",
                                   "allowed_providers":["local"]})["project"]
        startup = "after dashboard exit" if check_desktop else "in headless mode"
        print(f"Fresh encrypted daemon responds {startup}",flush=True)
        if not with_draft:
            if upgrade_to:
                spec_hash=rpc("status",project=project)["spec_hash"]
                rpc("setup_environment",project=project,roots={},replicated=False,validation=False,
                    approved_spec=spec_hash)
                if not rpc("status",project=project)["vm"]:
                    raise RuntimeError("The original installation did not save its guest settings")
            return verify_recovery(project)
        limits=initial["contribution"]
        if not while_active:
            print(f"Local draft waits for {limits['idle_seconds']} idle seconds on AC power.",flush=True)
        scope=json.loads(output([daemon,"scope",project]))
        if scope["spec"]["name"]!="Test railway" or scope["enrolled"]:
            raise RuntimeError("Unexpected project access before enrollment")
        output(draft_enrollment(daemon, project, scope["spec_hash"], while_active), timeout=75)
        verify_limits(limits, rpc("status",project=project)["contribution"], while_active)
        enrolled=json.loads(output([daemon,"scope",project]))
        if not enrolled["validation"] or len(enrolled["workers"])!=1:
            raise RuntimeError("Incorrect local grant after enrollment")
        rpc("objective",project=project,title="Write a very short specification for an express train that skips intermediate stations. Submit the summary as the deliverable and no edits.")
        end=time.monotonic()+(360 if crash_worker else 180)+(0 if while_active else limits["idle_seconds"])
        interrupted=None
        last=None
        while time.monotonic()<end:
            status=rpc("status",project=project)
            if status["accounts"] or any(b["provider"]!="local" for b in status["bindings"]):
                raise RuntimeError("Unexpected provider")
            progress=[len(status["view"]["agents"]),list(status["states"].values()),[j["label"] for j in status["jobs"]],status["blocked"]]
            if progress!=last:
                print(progress,flush=True)
                last=progress
            errors=[a["message"] for a in status["activity"] if a["error"]]
            if errors:raise RuntimeError(str(errors))
            if crash_worker and not interrupted:
                active=next((j for j in status["jobs"] if j["operation"]["kind"]=="implement"
                    and (j["progress"] or {}).get("response_bytes",0)>0),None)
                if active:
                    interrupted=active["operation"]["attempt"]
                    elapsed=restart_after_loss("kithrail-model" if apple else "bwrap","local draft generation")
                    state=rpc("status",project=project,focus=active["task"])
                    old=state["view"]["attempts"][interrupted]
                    if (not old["suspended"] or not old["checkpoint"] or old["result"] or old["failure"]
                            or state["view"]["candidates"] or state["network"] or state["accounts"]):
                        raise RuntimeError("Interrupted attempt did not recover at a checkpoint")
                    print(f"Model exited in {elapsed:.2f}s. Restart preserved an interrupted attempt.",flush=True)
                    continue
            for key,candidate in status["view"]["candidates"].items():
                if crash_worker and (not interrupted or candidate["attempt"]==interrupted):
                    raise RuntimeError("Expected a fresh attempt after interruption")
                if status["gates"][key]=="review":
                    queue=status["review_queue"][key]
                    if queue["remaining"]!=2 or queue["eligible"] or queue["local"] or queue["split"]:
                        raise RuntimeError("Single-author project should require two more independent reviewers")
                    result=rpc("evidence",project=project,object=candidate["artifact"])
                    if not all(w in result["summary"].lower() for w in ["station","train"]):
                        raise RuntimeError("Missing content in generated draft: "+result["summary"])
                    print("Verified local draft",result["summary"],flush=True)
                    rpc("stop_local")
                    if rpc("status")["contribution"]["enabled"]:raise RuntimeError("Local stop failed")
                    return verify_recovery(project)
            if not status["jobs"] and status["blocked"]:
                time.sleep(2)
            else:
                time.sleep(.10 if crash_worker and not interrupted else .45)
        raise RuntimeError(f"Draft timed out. Last reported limits or activity: {last}")
    finally:
        shutdown()


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package",type=Path)
    parser.add_argument("--headless",action="store_true",help="Skip the dashboard. This does not override idle requirements.")
    add_activity_option(parser)
    parser.add_argument("--guest",action="store_true",help="test private VMs before creating a project")
    parser.add_argument("--graphics",choices=("godot","blender"),help="render the built-in scene or compare a Blender export before enrollment")
    parser.add_argument("--draft",action="store_true")
    parser.add_argument("--baseline",action="store_true")
    parser.add_argument("--crash-guest",action="store_true",help="interrupt a private daemon during a baseline check, restart and repeat (requires --headless and pgrep)")
    parser.add_argument("--crash-worker",action="store_true",help="interrupt a private daemon during a live local draft and require autonomous recovery (requires --headless and pgrep)")
    parser.add_argument("--upgrade-to",type=Path,help="reopen the temporary profile and restore its backup in this newer package")
    args=parser.parse_args()
    if args.while_active and not (args.draft or args.crash_worker):
        parser.error("--while-active applies only to --draft or --crash-worker")
    if (args.crash_guest or args.crash_worker) and not args.headless:
        parser.error("Crash testing requires --headless")
    with tempfile.TemporaryDirectory(prefix="krt-") as folder:
        verify(args.package.resolve(),Path(folder).resolve(),not args.headless,args.draft or args.crash_worker,args.baseline,args.guest,args.crash_guest,args.crash_worker,
               args.upgrade_to.resolve(strict=True) if args.upgrade_to else None, while_active=args.while_active, graphics=args.graphics)


if __name__=="__main__":
    main()
