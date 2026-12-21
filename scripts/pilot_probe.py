"""Supply selected pinned, non-secret source trees to the private x86 test guest."""
import hashlib
import json
from pathlib import Path
import stat
import subprocess

from build_tools import require
from pilot_dependencies import reviewed_pilot


def add_sources(overlay,repositories,temp):
    spec=reviewed_pilot()
    folders={
        "game.shared":["src/rust","src/world/buildings/recipes","src/world/buildings/styles",
                       "src/world/infrastructure","src/world/generation/recipes","src/world/terrain/shaders",
                       "src/character/human/physics/body/asset.json","src/character/human/shaders",
                       "src/world/vegetation/trees/oak",
                       "src/ui/fonts/lato/regular","src/audio/menu/splash","viewer"],
        "game.godot":["rust/game","rust/shared","rust/regression","rust/tool_project.rs","rust/model-tools","Tools/build_rust_host.sh"],
    }
    env={"HOME":str(temp),"PATH":"/usr/bin:/bin","GIT_CONFIG_GLOBAL":"/dev/null","GIT_CONFIG_NOSYSTEM":"1",
         "GIT_NO_LAZY_FETCH":"1","GIT_TERMINAL_PROMPT":"0","GIT_NO_REPLACE_OBJECTS":"1",
         "GIT_OPTIONAL_LOCKS":"0","GIT_ALLOW_PROTOCOL":""}
    size=0
    count=0
    created=set()
    for r in spec["repos"]:
        name=r["name"]
        cwd=(repositories/name).resolve(strict=True)
        require(cwd.parent==repositories.resolve() and all(
            any(f==i or f.startswith(i+"/") for i in r["inputs"]) for f in folders[name]),
            "Inputs outside authorized roots")
        git=["/usr/bin/git","--no-pager","-c","core.hooksPath=/dev/null","-c","core.fsmonitor=false","-c","protocol.allow=never"]
        records=subprocess.check_output(git+["ls-tree","-rzl",r["revision"],"--",*folders[name]],env=env,cwd=cwd,timeout=30)
        with subprocess.Popen(git+["cat-file","--batch"],env=env,stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE,cwd=cwd) as batch:
            try:
                for item in records.rstrip(b"\0").split(b"\0"):
                    header,_,raw=item.partition(b"\t")
                    mode,kind,oid,length=header.split()
                    rel=raw.decode()
                    parts=rel.split("/")
                    require(len(raw)<1024 and kind==b"blob" and mode in [b"100644",b"100755"] and
                            not any(i in (".","..","",".git",".aws",".ssh") or i.startswith(".env") for i in parts)
                            and not rel.endswith((".pem",".key","auth.json","credentials.json"))
                            and not any(rel==i or rel.startswith(i+"/") for i in r.get("excluded",[])),
                            "Ineligible input")
                    size+=int(length)
                    count+=1
                    require(size<=64*1024*1024 and count<=8000,"Source probe exceeds limit")
                    batch.stdin.write(oid+b"\n")
                    batch.stdin.flush()
                    require(batch.stdout.readline()==oid+b" blob "+length+b"\n","Git metadata mismatch")
                    body=batch.stdout.read(int(length))
                    require(hashlib.sha1(b"blob "+length+b"\0"+body).hexdigest()==oid.decode() and batch.stdout.read(1)==b"\n",
                            "Incorrect Git object")
                    parents=["pilot",name]+parts[:-1]
                    for n in range(1,len(parents)+1):
                        directory="/".join(parents[:n])
                        if directory not in created:
                            overlay.write(directory,mode=stat.S_IFDIR|0o755)
                            created.add(directory)
                    overlay.write("pilot/"+name+"/"+rel,body,stat.S_IFREG|(0o755 if mode==b"100755" else 0o644))
            finally:
                batch.stdin.close()
    print(f"Selected {count} pinned files and {size} bytes",flush=True)
