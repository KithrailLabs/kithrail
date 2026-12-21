#!/usr/bin/env python3
"""Exercise a reviewed, non-catalog Ollama model in a disposable work queue.

Use a local standalone chat GGUF after reviewing the model and its license.
The three reviewers must already be installed. No remote provider, public
repository, external billing account or personal Kithrail profile is used.
"""
import argparse
import json
import re
import tempfile
import time
from pathlib import Path

from fleet_soak import require
from soak import Node
from verify_backlog import READERS, ROUTES, submit, verify_documents
from verify_install import add_activity_option, verify_limits


def options(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True, help="Packaged kithraild executable")
    parser.add_argument("--library", type=Path, required=True, help="Explicit Ollama models folder")
    parser.add_argument("--tag", required=True, help="Exact local tag, including the version")
    parser.add_argument("--approved-sha256", required=True,
                        help="Weight digest for which you have reviewed the license and approved this test")
    parser.add_argument("--timeout", type=int, default=1800)
    add_activity_option(parser)
    args = parser.parse_args(argv)
    if not re.fullmatch("[a-f0-9]{64}", args.approved_sha256) or ":" not in args.tag:
        parser.error("Select an exact tag and its reviewed, lowercase SHA-256 digest")
    if args.timeout <= 0:
        parser.error("Choose a positive timeout")
    return args


def reviewed_model(rows, args):
    matches = [row for row in rows if row["reference"] == args.tag]
    require(len(matches) == 1, "Supply exactly one installed tag")
    row = matches[0]
    require(row.get("expected") and not row.get("reason"), row.get("reason") or "Unavailable model")
    candidate = row["candidate"]
    model = candidate["model"]
    require(model["sha256"] == args.approved_sha256 and not candidate["built_in"]
            and model["license"] in ("MIT", "Apache-2.0") and candidate["license_sha256"],
            "Select matching, non-catalog chat weights with verified MIT or Apache-2.0 terms")
    return row


def run(node, args):
    start = time.monotonic()
    initial = node.rpc("status")
    require(not initial["projects"] and not initial["network"] and not initial["accounts"]
            and not initial["contribution"]["enabled"], "Expected a fresh offline node")
    require(set(READERS) <= set(initial["installed"]), "Install the full local team first")
    folder = str(args.library.absolute())
    row = reviewed_model(node.rpc("inspect_ollama", library=folder)["entries"], args)
    approved = dict(library=folder, reference=args.tag, expected=row["expected"])
    terms = node.rpc("ollama_terms", **approved)
    require(terms["terms"], "Missing verified license text")
    imported = node.rpc("import_ollama", **approved, accept_license=True)
    model = row["candidate"]["model"]
    require(imported["verified"] and imported["model"] == model["name"], "Unverified model")
    current = node.rpc("status")
    require(current["contribution"] == initial["contribution"] and not current["bindings"]
            and not current["jobs"], "Import enabled contributions")
    print("Verified native import", model["name"], model["license"], flush=True)
    spec = dict(version=1, name="Station notices", vision="Write accurate passenger notices for a railway.",
                allowed_providers=["local"], publish=False,
                allowed_model_licenses=sorted({"Apache-2.0", model["license"]}))
    project = node.rpc("create", spec=spec)["project"]
    node.rpc("pause", project=project, paused=True)
    status = node.rpc("status", project=project)
    policy = status["project_focus"]["policy"]
    policy["projects"] = dict(mode="full", project=project)
    node.rpc("set_project_focus", expected=status["project_focus"]["expected"], policy=policy)
    team = [dict(model=model["name"], skills=["draft", "classify"], gpu=False)]
    team.extend(dict(model=reader, skills=["review"], gpu=False) for reader in READERS)
    node.rpc("setup_team", project=project, team=team, roots={}, validation=True,
             approved_spec=status["spec_hash"], while_active=args.while_active)
    route = ROUTES[0]
    routes = {submit(node, project, route): route}
    node.stop()
    node.start()
    node.rpc("pause", project=project, paused=False)
    previous = None
    while time.monotonic() - start < args.timeout:
        status = node.rpc("status", project=project)
        view = status["view"]
        verify_limits(initial["contribution"], status["contribution"], args.while_active)
        require(status["project_focus"]["policy"] == policy and not status["accounts"]
                and not status["network"] and all(b["provider"] == "local" for b in status["bindings"]),
                "Worker lost its focus or local constraints")
        require(not any(t["question"] for t in view["tasks"].values()), "Worker needs guidance")
        progress = (len(view["agents"]), status["blocked"], [j["label"] for j in status["jobs"]],
                    list(status["states"].values()))
        if progress != previous:
            print(round(time.monotonic() - start, 1), progress, flush=True)
            previous = progress
        if progress[3] == ["completed"] and not status["jobs"]:
            break
        time.sleep(0.75)
    else:
        raise RuntimeError(f"Timed out before completion. Last state {previous}")
    authors = {key for key, agent in view["agents"].items()
               if agent["model"] == model["name"] and agent["weight_license"] == model["license"]
               and agent["profile"]["name"].strip()}
    task, = view["tasks"].values()
    result = view["candidates"][task["accepted"]]
    require(len(authors) == 1 and set(result["authors"]) == authors, "Unattributed or substituted writer")
    require(args.tag not in json.dumps(view) and folder not in json.dumps(view),
            "Local import metadata entered the project")
    approvals = verify_documents(node, status, routes)
    node.stop(crash=True)
    node.start()
    restored = node.rpc("status", project=project)
    require(restored["view"] == view and verify_documents(node, restored, routes) == approvals,
            "Restart changed the worker identity, reviewed document or evidence")
    node.rpc("stop_local")
    print(json.dumps(dict(result="passed", elapsed=round(time.monotonic() - start, 1),
                          completed=1, approvals=approvals, agents=len(view["agents"]), accounts=0)))


def main():
    args = options()
    with tempfile.TemporaryDirectory(prefix="kr-import-") as folder:
        node = Node(Path(folder).resolve(), args.binary.resolve(strict=True), "test", mode="offline")
        try:
            run(node, args)
        finally:
            node.stop()


if __name__ == "__main__":
    main()
