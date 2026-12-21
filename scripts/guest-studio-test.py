"""Optional diagnostic for the private x86 smoke guest. Never run on the host."""
import base64
import json
import os
from pathlib import Path
import struct
from subprocess import Popen, PIPE, STDOUT
from threading import Event, Thread
import signal
import time
import zlib
import re
import tomllib

assert os.getuid() == 1000 and Path.cwd() == Path("/work/game.shared")
signal.alarm(720)
os.environ.update(LIBGL_ALWAYS_SOFTWARE="1", GALLIUM_DRIVER="llvmpipe",
                  XKB_CONFIG_ROOT="/usr/share/X11/xkb", XLOCALEDIR="/usr/share/X11/locale",
                  LP_NUM_THREADS="2", LIBGL_DRIVERS_PATH="/usr/lib/x86_64-linux-gnu/dri")
display = Popen(["Xvfb", "-screen", "0", "1440x900x24", "-displayfd", "1",
                 "-nolisten", "tcp", "-ac", "-noreset", "-fp", "built-ins"], stdout=PIPE)
try:
    os.environ["DISPLAY"] = f":{int(display.stdout.readline())}"
    studio = Popen(["godot","--path","viewer","--rendering-method","gl_compatibility",
                     "--rendering-driver","opengl3","--audio-driver","Dummy","--max-fps","10"],
                   stdout=PIPE,stderr=STDOUT)
    failed = Event()
    def report():
        for line in studio.stdout:
            print(line.decode(errors="replace").rstrip(),flush=True)
            if b"ERROR:" in line or b"failed to load resource" in line or b"[panic" in line:
                failed.set()
    monitor=Thread(target=report,daemon=True)
    monitor.start()
    try:
        deadline = time.monotonic()+240
        while not Path("viewer/.review_bridge/session.json").is_file():
            assert not failed.is_set() and studio.poll() is None and time.monotonic() < deadline, "Studio unavailable"
            time.sleep(0.1)
        name = tomllib.loads(Path("viewer/mcp/Cargo.toml").read_text())["package"]["name"]
        assert len(name) <= 128 and re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_-]*-studio-mcp",name)
        server = Path("viewer/.studio-bin") / name
        assert server.is_file() and not server.is_symlink()
        broker = Popen([server,"--viewer","/work/game.shared/viewer"],
                       stdin=PIPE, stdout=PIPE)
        next_id = 0
        def rpc(method, params):
            global next_id
            next_id += 1
            data = {"method":method,"params":params,"id":next_id,"jsonrpc":"2.0"}
            broker.stdin.write(json.dumps(data).encode()+b"\n")
            broker.stdin.flush()
            reply = json.loads(broker.stdout.readline())
            assert reply["id"] == next_id and "result" in reply
            assert not reply["result"].get("isError"), str(reply)[:512]
            return reply["result"]
        def call(name, **arguments):
            return rpc("tools/call",dict(name=name,arguments=arguments))["content"]
        try:
            rpc("initialize",{"protocolVersion":"2025-06-18"})
            available = set(json.loads(call("list_assets")[0]["text"])["assets"])
            model = "world/vegetation/trees/oak"
            assert model in available, sorted(available)[:20]
            call("select_asset", asset_id=model)
            state = json.loads(call("list_assets")[0]["text"])
            assert state["selected"] == model, "Studio did not select the requested model"
            picture = call("capture_screenshot",include_ui=True,branded=False)[1]
            assert picture["mimeType"] == "image/png"
            png = base64.b64decode(picture["data"],validate=True)
            assert png[:8] == b"\x89PNG\r\n\x1a\n"
            width,height = struct.unpack(">II",png[16:24])
            assert width>400 and height>240 and len(png)>1024
            offset=8
            while offset < len(png):
                size=struct.unpack(">I",png[offset:offset+4])[0]
                end=offset+size+8
                assert zlib.crc32(png[offset+4:end])==struct.unpack(">I",png[end:end+4])[0]
                offset=end+4
            assert offset==len(png) and not failed.is_set(), "Invalid capture or Studio startup errors"
            print(f"Studio returned a {width} by {height} capture of {model}, {len(png)} bytes", flush=True)
        finally:
            broker.kill()
            broker.wait()
    finally:
        studio.kill()
        studio.wait()
        monitor.join(timeout=3)
        assert not failed.is_set(), "Studio reported runtime errors"
finally:
    display.kill()
    display.wait()
