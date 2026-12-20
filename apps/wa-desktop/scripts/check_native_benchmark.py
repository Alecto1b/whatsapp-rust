"""Verify the offline native tour and its diagnostic Linux process samples."""
import argparse
import json
import math
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("binary", type=Path)
p.add_argument("reference_demo", type=Path)
p.add_argument("--expect-cpu-vulkan", action="store_true")
p.add_argument("--attribute-pss", action="store_true", help="separate, intrusive Linux mapping diagnostics")
p.add_argument("--timeout", type=float, default=185.0)
p.add_argument("--output-root", type=Path, default=Path.cwd())
args = p.parse_args()
binary = args.binary.resolve(strict=True)
fixtures = args.reference_demo.resolve(strict=True)
run = Path(tempfile.mkdtemp(prefix="wa-native-smoke-", dir=args.output_root)).resolve()
env = dict(os.environ)
env["RUST_LOG"] = "warn,wa_desktop=info"
if args.expect_cpu_vulkan:
    env["RUST_LOG"] += ",iced_wgpu::window::compositor=info"

def selected_vulkan_cpu(raw_log):
    adapter = re.search(
        r"iced_wgpu::window::compositor\] Selected: AdapterInfo \{([^}]*)\}",
        raw_log,
    )
    if (
        adapter
        and re.search(r"^\s*device_type: Cpu,\s*$", adapter[1], re.MULTILINE)
        and re.search(r"^\s*backend: Vulkan,\s*$", adapter[1], re.MULTILINE)
    ):
        return adapter[0]
    return None

def observed_scroll_phases(raw_log):
    return list(re.finditer(
        r"Adapted offline scroll observed (\S+) at "
        r"(Settle|Check \{ sweep: [0-9]+ \}):[^\r\n]*",
        raw_log,
    ))


EXPECTED_SCROLL_PHASES = [
    ("bench-last", "Settle"),
    ("bench-photo-000", "Check { sweep: 0 }"),
    ("bench-last", "Check { sweep: 1 }"),
    ("bench-photo-000", "Check { sweep: 2 }"),
    ("bench-last", "Check { sweep: 3 }"),
]

def verify_diagnostic(report, expected_phases, expected_checks):
    if type(report.get("schema")) is not int or report["schema"] != 2:
        raise SystemExit("Unsupported diagnostic report schema")

    def finite_positive(value):
        return type(value) in (float, int) and value > 0 and math.isfinite(value)

    if (
        report.get("status") != "invalid"
        or report.get("reason") != "timed frame marks are incomplete"
        or report.get("frames") != {}
        or report.get("metric") != "pss"
        or report.get("metric_other") != "rss"
        or report.get("app") != {"event": "start", "window": [1280, 800], "source": "iced_redraw"}
        or report.get("checks") != expected_checks
        or not finite_positive(report.get("startup_ms"))
    ):
        raise SystemExit(f"Unexpected diagnostic report: {report.get('status')!r}, {report.get('reason')!r}")
    phases = report.get("phases", [])
    if [p.get("name") for p in phases] != [name for name, _ in expected_phases]:
        raise SystemExit("Diagnostic report did not include the seven phases in order")
    def describe_sample(row):
        def part(key):
            value = row[key]
            return "n/a" if value is None else f"{value:.2f}"

        return (
            f"PSS={row['mb']:.2f} MB, RSS={row['other_mb']:.2f} MB "
            f"(PSS anonymous={part('pss_anon_mb')}, file={part('pss_file_mb')}, "
            f"shared={part('pss_shmem_mb')} MB, t={row['t']:.2f}s)"
        )

    last_t = 0
    count = 0
    for phase in phases:
        samples = phase.get("samples", [])
        if len(samples) < 2 or phase.get("end") != samples[-1]:
            raise SystemExit(f"Missing phase samples or boundary: {phase['name']}")
        for row in samples:
            t, pss, rss = row.get("t"), row.get("mb"), row.get("other_mb")
            if not (
                finite_positive(t) and t > last_t
                and finite_positive(pss) and finite_positive(rss) and pss <= rss
            ):
                raise SystemExit(f"Invalid process sample: {row!r}")
            split_keys = ("pss_anon_mb", "pss_file_mb", "pss_shmem_mb")
            if not all(
                key in row and (
                    row[key] is None
                    or type(row[key]) in (float, int)
                    and math.isfinite(row[key]) and 0 <= row[key] <= pss
                )
                for key in split_keys
            ):
                raise SystemExit(f"Invalid PSS category: {row!r}")
            last_t = t
        count += len(samples)
        peak = max(samples, key=lambda row: row["mb"])
        if phase.get("max_mb") != peak["mb"]:
            raise SystemExit(f"Phase peak does not match process samples: {phase['name']}")
        print(
            f"Diagnostic {phase['name']}: {len(samples)} samples; "
            f"peak {describe_sample(peak)}; end {describe_sample(samples[-1])}"
        )
    if report.get("settled_mb") != phases[-1]["end"]["mb"]:
        raise SystemExit("Final idle PSS does not match the last phase boundary")
    print(f"Diagnostic only: {count} real Linux process samples; no frame or parity result.")


logfile = run / "desktop.log"
measurement = run / "measurement"
marks = measurement / "fixture-cache/desktop-benchmark-marks.jsonl"
print(f"Diagnostic files: {run}", flush=True)

with logfile.open("wb") as log:
    child = subprocess.Popen(
        [str(binary), "--benchmark-measure", str(fixtures), str(measurement)],
        stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT, env=env,
        start_new_session=True,
    )
    observer = None
    if args.attribute_pss:
        from benchmark_mapping_pss import Attribution
        observer = Attribution(child.pid, binary)
    try:
        status = child.wait(timeout=args.timeout)
    except subprocess.TimeoutExpired:
        # The Rust sampler and its native child share this isolated group.
        try:
            os.killpg(child.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        child.wait()
        raise SystemExit(f"Native measurement timed out.\n{logfile.read_text(errors='replace')[-6000:]}")
    finally:
        attribution = observer.finish() if observer is not None else []


raw_log = logfile.read_text(errors="replace")
adapter = selected_vulkan_cpu(raw_log) if args.expect_cpu_vulkan else None
failure = re.search(r"\bERROR\b[^\n]*(?:Offline benchmark|offline benchmark)[^\n]*", raw_log)
if status != 0 or failure:
    raise SystemExit(f"Native measurement failed (status {status}).\n{raw_log[-6000:]}")

switch = raw_log.find("Offline benchmark dispatched 50 chat switches")
picker = raw_log.find("Offline benchmark dispatched 24 picker cues")
search_done = raw_log.find(
    "Offline benchmark verified three visible search result lists, both scroll directions and cleared the queries"
)
window = list(re.finditer(
    r"Offline benchmark native window state: minimized=(true|false), elapsed_ms=([0-9]+)",
    raw_log,
))
redraw = list(re.finditer(
    r"Offline benchmark restored redraw observed: elapsed_ms=([0-9]+)", raw_log
))
settled = list(re.finditer(
    r"Offline benchmark restored window settled: elapsed_ms=([0-9]+)", raw_log
))
if not (0 <= switch < picker < search_done and len(window) >= 2 and settled and marks.is_file()):
    raise SystemExit(f"Missing native milestone evidence.\n{raw_log[-6000:]}")

if (
    [event[1] for event in window] != ["true", "false"]
    or window[0].start() < search_done
    or not 113_200 <= int(window[0][2]) < 121_700
    or not 122_200 <= int(window[1][2]) < 123_500
):
    raise SystemExit(f"Unexpected native window state sequence.\n{raw_log[-6000:]}")
if (
    len(redraw) != 1 or len(settled) != 1
    or not window[1].end() < redraw[0].start() < settled[0].start()
    or not int(window[1][2]) <= int(redraw[0][1]) < 123_200
    or not 161_000 <= int(settled[0][1]) < 162_000
):
    raise SystemExit(f"Unexpected post-restore redraw or settle sequence.\n{raw_log[-6000:]}")
for event in [*window, *redraw, *settled]:
    print(event[0])
search = list(re.finditer(
    r"Offline benchmark visible search results: ([a-z]+), ([1-9][0-9]*) matches",
    raw_log,
))
if (
    [hit[1] for hit in search] != ["the", "you", "are"]
    or search[0].start() < picker
    or search[-1].end() > search_done
):
    raise SystemExit(f"Unexpected visible search sequence.\n{raw_log[-6000:]}")
wheel = list(re.finditer(
    r"Offline benchmark verified search scroll: ([a-z]+), (down|up)",
    raw_log,
))
expected_wheel = [
    (query, direction)
    for query in ("the", "you", "are")
    for direction in ("down", "up")
]
if [event.groups() for event in wheel] != expected_wheel:
    raise SystemExit(f"Unexpected search scroll sequence.\n{raw_log[-6000:]}")
for index, hit in enumerate(search):
    down, up = wheel[2 * index:2 * index + 2]
    limit = search[index + 1].start() if index + 1 < len(search) else search_done
    if not hit.end() < down.start() < up.start() < limit:
        raise SystemExit(f"Search scroll evidence out of order.\n{raw_log[-6000:]}")
    print(hit[0], down[0], up[0], sep="\n")
records = [json.loads(line) for line in marks.read_text().splitlines()]
expected = {"event": "start", "window": [1280, 800], "source": "iced_redraw"}
expected_phases = [
    ("settle", 0), ("scroll", 10_000), ("churn", 44_000),
    ("picker", 74_600), ("search", 92_200),
    ("minimized", 111_700), ("settle-again", 120_700),
]
checks_by_phase = {
    "settle": ["settle: newest message shown"],
    "scroll": [
        "scroll 1: reached the oldest message",
        "scroll 1: back at the newest message",
        "scroll 2: reached the oldest message",
        "scroll 2: back at the newest message",
    ],
    "search": ["search: results listed"] * 3,
    "minimized": ["minimized: window reports minimized"],
}
if len(records) != 18 or records[0] != expected:
    raise SystemExit(f"Unexpected diagnostic phase stream: {records!r}")
seen = iter(records[1:])
expected_checks = []
for i, (name, due) in enumerate(expected_phases):
    mark = next(seen)
    at = mark.get("elapsed_ms")
    if (
        mark != {"event": "phase", "phase": name, "elapsed_ms": at}
        or type(at) is not int or not due <= at <= due + 500
    ):
        raise SystemExit(f"Unexpected diagnostic phase observation: {mark!r}")
    print(f"Diagnostic phase: {name}, elapsed_ms={at}")
    until = expected_phases[i + 1][1] if i + 1 < len(expected_phases) else 161_000
    for check_name in checks_by_phase.get(name, []):
        check = next(seen)
        checked_at = check.get("elapsed_ms")
        if (
            check != {"event": "check", "name": check_name, "ok": True, "elapsed_ms": checked_at}
            or check.get("ok") is not True
            or type(checked_at) is not int or not at <= checked_at < until
        ):
            raise SystemExit(f"Unexpected diagnostic UI check: {check!r}")
        expected_checks.append({**check, "phase": name})
        at = checked_at
end = next(seen)
if end != {"event": "end", "elapsed_ms": int(settled[0][1])}:
    raise SystemExit(f"Unexpected diagnostic end observation: {end!r}")
phases = observed_scroll_phases(raw_log)
observed = [phase.groups() for phase in phases]
if observed != EXPECTED_SCROLL_PHASES or phases[-1].end() > switch:
    raise SystemExit(f"Unexpected visible scroll sequence before churn.\n{raw_log[-6000:]}")
for phase in phases:
    print(phase[0])
if args.expect_cpu_vulkan:
    if not adapter:
        raise SystemExit(f"Native smoke did not verify the CPU Vulkan adapter.\n{raw_log[-6000:]}")
    print(adapter)
print("Native first redraw, adapted scroll, visible search, native window and restore-redraw gates passed; 50 chats and 24 picker cues dispatched.")
report = json.loads((measurement / "diagnostic.json").read_text())
verify_diagnostic(report, expected_phases, expected_checks)

if args.attribute_pss:
    print("Intrusive mapping diagnostic only; times are relative to observer start.")
    valid = 0
    for elapsed, cost, buckets in attribution:
        if buckets is None:
            print(f"Mapping PSS at {elapsed:.2f}s unavailable.")
            continue
        valid += 1
        values = ", ".join(f"{k}={v / 1024:.2f} MiB" for k, v in sorted(buckets.items()))
        print(f"Mapping PSS at {elapsed:.2f}s (scan {cost * 1000:.0f}ms): {values}")
    print(f"Mapping attribution: {valid}/{len(attribution)} snapshots parsed; names are hints only.")
