#!/usr/bin/env python3
"""Read the pilot's pinned lockfiles with Git plumbing and prepare a private offline registry."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from build_tools import require
from cargo_layer import vendor, layer_digest

PILOT=Path(__file__).resolve().parents[1]/"examples/game-pilot.json"


def reviewed_pilot(path=None):
    """Apply only the reviewed commit pair to the read-only local tool plan."""
    choice=path or os.environ.get("KITHRAIL_PILOT_SPEC")
    require(choice,"Set KITHRAIL_PILOT_SPEC or pass --spec with your private game-pilot preview")
    file=Path(choice)
    require(file.is_file() and file.stat().st_size <= 1024*1024,"Expected a local preview under 1 MiB")
    obj=json.loads(file.read_bytes())
    request=obj.get("spec",obj)
    spec=json.loads(PILOT.read_bytes())
    require(request.get("publish") is False and request.get("allowed_providers")==["local"]
            and len(request.get("repos",[]))==2,"Use a local-only game-pilot preview")
    require(request.get("dependencies")==spec["dependencies"],"Review the exact dependency manifests")
    for template,repo in zip(spec["repos"],request["repos"]):
        sha=repo.get("revision","")
        require(repo.get("name")==template["name"] and repo.get("remote")==template["remote"]
                and re.fullmatch("[a-f0-9]{40}",sha) and sha!="0"*40,
                "Review both local commits before using this template")
        for name in ("inputs","excluded","writable","generated"):
            require(repo.get(name,[])==template.get(name,[]),"Use the original game-pilot scope")
        template["revision"]=sha
    shared=spec["repos"][0]["revision"]
    require(request.get("toolchains",{}).get("studio")==shared,"Studio must match the shared commit")
    spec["toolchains"]["studio"]=shared
    return spec


def pinned_inputs(spec, repositories, stage):
    repos={r["name"]:r for r in spec["repos"]}
    require(set(repos)=={"game.shared","game.godot"} and spec["toolchains"]["studio"]==repos["game.shared"]["revision"],
            "Use the reviewed sibling checkouts and matching Studio revision")
    result=[]
    for name in spec["dependencies"]:
        if not name.endswith("/Cargo.lock"):
            continue
        repo,relative=name.split("/",1)
        require(repo in repos and re.fullmatch(r"[a-zA-Z0-9_\-/]+/Cargo\.lock",relative) and
                any(relative.startswith(p+"/") or relative==p for p in repos[repo]["inputs"]) and
                not any(relative.startswith(p+"/") or relative==p for p in repos[repo].get("excluded",[])),
                "Unauthorized dependency manifest")
        root=(repositories/repo).resolve(strict=True)
        sha=repos[repo]["revision"]
        require(root.parent==repositories and re.fullmatch("[a-f0-9]{40}",sha),"Unexpected repository or revision")
        cmd=["/usr/bin/git","--no-pager","-c","core.hooksPath=/dev/null","-c","core.fsmonitor=false",
             "-c","protocol.allow=never","cat-file"]
        env={"HOME":str(stage),"PATH":"/usr/bin:/bin","GIT_CONFIG_GLOBAL":"/dev/null",
             "GIT_CONFIG_NOSYSTEM":"1","GIT_NO_LAZY_FETCH":"1","GIT_TERMINAL_PROMPT":"0",
             "GIT_NO_REPLACE_OBJECTS":"1","GIT_OPTIONAL_LOCKS":"0","GIT_ALLOW_PROTOCOL":""}
        def read(op):
            return subprocess.check_output(cmd+[op,f"{sha}:{relative}"],env=env,cwd=root,
                                           stdin=subprocess.DEVNULL,timeout=15)
        require(0<int(read("-s"))<=16*1024*1024,"Unexpected lockfile size")
        dest=stage/(str(len(result))+".lock")
        dest.write_bytes(read("blob"))
        result.append(dest)
    require(result,"No Cargo dependency manifests")
    return result


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--spec",type=Path,help="Reviewed local preview from connect-project game-pilot")
    parser.add_argument("--repositories",type=Path,required=True,help="Parent of game.shared and game.godot")
    parser.add_argument("--cache",type=Path,required=True)
    parser.add_argument("--download-mib",type=int,default=0)
    parser.add_argument("--max-mib",type=int,default=2048)
    parser.add_argument("--output",type=Path,required=True,help="New dependency layer")
    args=parser.parse_args()
    spec=reviewed_pilot(args.spec)
    require(not os.path.lexists(args.output) and args.max_mib>0 and args.download_mib>=0,"Invalid output or budget")
    args.cache.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="kr-pilot-") as temp:
        stage=Path(temp)
        args.manifest=pinned_inputs(spec,args.repositories.resolve(strict=True),stage)
        folder=stage/"layer"
        folder.mkdir()
        stats=vendor(args,folder)
        (folder/"cargo/pilot.json").write_text(json.dumps({"studio":spec["toolchains"]["studio"],
            "bases":{r["name"]:r["revision"] for r in spec["repos"]},"manifests":spec["dependencies"]},indent=2)+"\n")
        stats["sha256"]=layer_digest(folder,pilot=True)
        shutil.copytree(folder,args.output)
        print(json.dumps(stats))


if __name__=="__main__":
    main()
