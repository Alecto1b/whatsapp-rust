"""Check the adapted, offline native GUI through picker dispatch, not parity."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("binary", type=Path)
p.add_argument("reference_demo", type=Path)
p.add_argument("--timeout", type=float, default=120.0)
p.add_argument("--output-root", type=Path, default=Path.cwd())
args = p.parse_args()
binary = args.binary.resolve(strict=True)
fixtures = args.reference_demo.resolve(strict=True)
run = Path(tempfile.mkdtemp(prefix="wa-native-smoke-", dir=args.output_root)).resolve()
env = dict(os.environ)
for k in ("DATA", "CACHE", "CONFIG", "STATE"):
    isolated = run / k.lower()
    isolated.mkdir()
    env[f"XDG_{k}_HOME"] = str(isolated)
env["RUST_LOG"] = "warn,wa_desktop=info"
logfile = run / "desktop.log"
marks = run / "fixture-cache/desktop-benchmark-marks.jsonl"
print(f"Diagnostic files: {run}", flush=True)

with logfile.open("wb") as log:
    child = subprocess.Popen(
        [str(binary), "--benchmark-child", str(fixtures), str(marks.parent)],
        stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT, env=env,
    )
    try:
        deadline = time.monotonic() + args.timeout
        while True:
            raw_log = logfile.read_text(errors="replace")
            failure = re.search(r"\bERROR\b[^\n]*(?:Offline benchmark|offline benchmark)[^\n]*", raw_log)
            if failure:
                start_mark = marks.read_text().strip() if marks.is_file() else "missing"
                raise SystemExit(
                    f"{failure.group(0)}\nFirst-redraw mark: {start_mark}\n{raw_log[-6000:]}"
                )
            status = child.poll()
            if status is not None:
                raise SystemExit(f"Native app exited before verified milestones: {status}\n{raw_log[-6000:]}")
            switch = raw_log.find("Offline benchmark dispatched 50 chat switches")
            picker = raw_log.find("Offline benchmark dispatched 24 picker cues")
            if 0 <= switch < picker and marks.is_file():
                records = [json.loads(line) for line in marks.read_text().splitlines()]
                expected = {"event": "start", "window": [1280, 800], "source": "iced_redraw"}
                if records != [expected]:
                    raise SystemExit(f"Unexpected smoke-only mark stream: {records!r}")
                print("Native first redraw and adapted scroll gate passed; 50 chats and 24 picker cues dispatched.")
                print("No complete tour, frame throughput, or comparison metrics.")
                break
            if time.monotonic() >= deadline:
                raise SystemExit(f"Native smoke timed out waiting for actual milestone evidence.\n{raw_log[-6000:]}")
            time.sleep(0.25)
    finally:
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(timeout=5)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
