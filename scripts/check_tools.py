#!/usr/bin/env python3
"""Exercise the tool lock and optionally boot a host-native disposable test VM."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

CLI=Path(__file__).resolve().with_name("build_tools.py")


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image",type=Path,required=True)
    parser.add_argument("--vm",type=Path)
    args=parser.parse_args()
    arch=json.loads((args.image/"image.json").read_text())["arch"]
    with tempfile.TemporaryDirectory(prefix="kithrail-tool-test-") as folder:
        root=Path(folder).resolve()
        tools=root/"tools"
        layer=root/"layer"
        lock=root/"files.json"
        program=tools/"bin/tool-test"
        program.parent.mkdir(parents=True)
        content="#!/bin/sh\nprintf 'isolated tool v3'\n"
        program.write_text(content)
        program.chmod(0o755)

        def run(action, *extra, fail=False):
            result=subprocess.run([sys.executable,"-B",CLI,action,"--root",tools,*extra],
                                  stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
            if fail==(result.returncode==0):
                raise RuntimeError(f"unexpected tool result {result.stdout} {result.stderr}")
            if fail and "ValueError" not in result.stderr:
                raise RuntimeError(result.stderr)

        pin=["--output",lock,"--arch",arch,"--tool","probe=3"]
        build=["--image",args.image,"--output",layer,"--lock",lock,"--max-mib","32"]
        link=tools/"unsafe"
        link.symlink_to("../outside")
        (root/"outside").write_text("never included")
        run("lock",*pin,fail=True)
        link.unlink()
        run("lock",*pin)
        program.write_text("changed")
        run("build",*build,fail=True)
        program.write_text(content)
        run("build",*build)
        run("build",*build,fail=True)
        print("Verified tool layer. Rejected escaping link, altered binary and existing destination.",flush=True)
        if args.vm:
            subprocess.run(["cargo","test","--offline","-p","kithrail-isolation","--test","appliance",
                            "actual_tool_layer","--","--ignored","--nocapture"],
                            cwd=CLI.parent.parent,check=True,
                            env=dict(os.environ,KITHRAIL_VM=str(args.vm.resolve()),KITHRAIL_IMAGE=str(layer)))


if __name__=="__main__":
    main()
