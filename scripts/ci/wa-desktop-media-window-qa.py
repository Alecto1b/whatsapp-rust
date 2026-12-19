#!/usr/bin/env python3
"""Linux/Xvfb media-window smoke. All inputs and captures are synthetic."""
import argparse
import hashlib
import json
import os
import re
import secrets
import select
from pathlib import Path
import shutil
import signal
import struct
import sys
import subprocess
import tempfile
import time
from contextlib import contextmanager


BASE = {"PATH": "/usr/bin:/bin", "LC_ALL": "C"}
PRIVATE = {
    "HOME": "home", "XDG_CONFIG_HOME": "config", "XDG_DATA_HOME": "data",
    "XDG_CACHE_HOME": "cache", "XDG_STATE_HOME": "state", "XDG_RUNTIME_DIR": "runtime",
    "XDG_CONFIG_DIRS": "config-dirs", "XDG_DATA_DIRS": "data-dirs",
}
TITLE = r"^(\([0-9]+\) )?WhatsApp$"


def require(ok, reason):
    if not ok:
        raise RuntimeError(reason)


class Shutdown(BaseException):
    """Supervisor signal; unwind instead of dying mid-cleanup."""


class Lifecycle:
    def __init__(self):
        self.requested = None
        self.delivered = False
        self.critical = 0
        self.children = []

    def handle(self, sig, _frame):
        if self.requested is None:
            self.requested = sig
        self.checkpoint()

    def checkpoint(self):
        if self.requested is not None and not self.delivered and not self.critical:
            self.delivered = True
            raise Shutdown()

    @contextmanager
    def defer(self):
        self.critical += 1
        try:
            yield
        finally:
            self.critical -= 1

    def launch(self, cmd, **kwargs):
        # Do not unwind between starting and recording a new session.
        # Caller checks any deferred signal inside its try/finally.
        with self.defer():
            proc = subprocess.Popen(cmd, start_new_session=True, **kwargs)
            self.children.append(proc)
        return proc

    @staticmethod
    def alive(proc):
        # Keep the leader unreaped until group cleanup, so its PID cannot
        # be recycled into an unrelated group while we still own this child.
        if proc.returncode is not None:
            return False
        return os.waitid(os.P_PID, proc.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT) is None

    @staticmethod
    def group_signal(proc, sig):
        require(proc.returncode is None, "refusing to signal a reaped QA child")
        try:
            require(os.getpgid(proc.pid) == proc.pid, "refusing a non-owned QA process group")
            os.killpg(proc.pid, sig)
        except ProcessLookupError:
            pass

    def cleanup(self, children=None):
        with self.defer():
            owned = list(reversed(self.children)) if children is None else list(children)
            owned = [child for child in owned if child in self.children]
            if not owned:
                return
            for child in owned:
                self.group_signal(child, signal.SIGTERM)
            start = time.monotonic()
            while time.monotonic() < start + 0.8:
                if time.monotonic() >= start + 0.15 and not any(self.alive(child) for child in owned):
                    break
                time.sleep(0.025)
            # A cleanly exited leader can leave children within its group.
            # Escalate only while the unreaped leader still reserves this PGID.
            for child in owned:
                self.group_signal(child, signal.SIGKILL)
            for child in owned:
                child.wait(timeout=2)
                self.children.remove(child)


LIFE = Lifecycle()


def run(args, *, payload=None, timeout=6, env=None):
    # Short-lived probes are not session leaders; reap their direct child
    # even if SIGINT/TERM reaches us in the middle of communicate().
    proc = None
    try:
        with LIFE.defer():
            proc = subprocess.Popen(
                args, stdin=subprocess.PIPE if payload is not None else subprocess.DEVNULL,
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=BASE if env is None else env,
            )
        LIFE.checkpoint()
        output, errors = proc.communicate(payload, timeout=timeout)
    except BaseException:
        if proc is not None:
            with LIFE.defer():
                proc.kill()
                proc.wait(timeout=2)
                proc.stdout.close()
                proc.stderr.close()
                if proc.stdin is not None:
                    proc.stdin.close()
        raise
    if proc.returncode:
        raise subprocess.CalledProcessError(proc.returncode, args, output, errors)
    return output


def capability(names):
    for name in names:
        if not shutil.which(name, path=BASE["PATH"]):
            raise SystemExit(f"BLOCKED: missing {name}")


def generate(root, channels):
    clip = root / "fixture.mp4"
    inputs = [
        "-f", "lavfi", "-i", "color=c=red:s=320x192:r=24:d=4",
        "-f", "lavfi", "-i", "color=c=cyan:s=320x192:r=24:d=4",
        "-f", "lavfi", "-i", "sine=f=600:r=48000:d=8",
    ]
    graph = "[0:v][1:v]concat=n=2:v=1:a=0[v]"
    if channels == 2:
        inputs += ["-f", "lavfi", "-i", "sine=f=1000:r=48000:d=8"]
        graph += ";[2:a][3:a]join=inputs=2:channel_layout=stereo:map=0.0-FL|1.0-FR[a]"
    run([
        "ffmpeg", "-nostdin", "-loglevel", "error", "-n", *inputs,
        "-filter_complex", graph, "-map", "[v]", "-map", "[a]" if channels == 2 else "2:a",
        "-c:v", "libx264", "-threads", "1", "-pix_fmt", "yuv420p", "-c:a", "aac",
        "-map_metadata", "-1", "-movflags", "+faststart", str(clip),
    ], timeout=20)
    info = json.loads(run([
        "ffprobe", "-v", "error", "-show_entries",
        "stream=codec_name,channels,width,height,avg_frame_rate:format=duration",
        "-of", "json", str(clip),
    ]))
    require(len(info["streams"]) == 2, "wrong fixture stream count")
    video, audio = info["streams"]
    require((video["codec_name"], video["width"], video["height"], video["avg_frame_rate"])
            == ("h264", 320, 192, "24/1"), "wrong fixture video")
    require((audio["codec_name"], audio["channels"]) == ("aac", channels), "wrong AAC layout")
    require(7.99 <= float(info["format"]["duration"]) <= 8.05, "wrong fixture duration")
    clip.chmod(0o600)
    return clip


def matches(rgb, color, width, height):
    require(len(rgb) == width * height * 3, "wrong RGB crop length")
    test = {
        "red": lambda r, g, b: r >= 185 and g <= 75 and b <= 75,
        "cyan": lambda r, g, b: r <= 75 and g >= 175 and b >= 175,
        "gold": lambda r, g, b: r >= 210 and 135 <= g <= 215 and b <= 50,
        "violet": lambda r, g, b: 130 <= r <= 205 and g <= 65 and b >= 175,
    }[color]
    count = sum(test(r, g, b) for r, g, b in zip(rgb[0::3], rgb[1::3], rgb[2::3]))
    return count * 10 >= 9 * width * height


def crop(png, width, height, x, y):
    return run(["convert", "png:-", "-colorspace", "sRGB", "-alpha", "off",
                "-crop", f"{width}x{height}+{x}+{y}", "+repage",
                "-depth", "8", "rgb:-"], payload=png, timeout=3)


def phase_matches(png, size, phase):
    w, h = size
    if phase == "chat-restored":
        return (matches(crop(png, 8, 8, w // 4 - 4, 8), "gold", 8, 8)
                and matches(crop(png, 8, 8, 3 * w // 4 - 4, 8), "violet", 8, 8))
    return matches(crop(png, 32, 32, w // 2 - 16, h // 2 - 16), phase, 32, 32)


def sealed_env(root, display):
    env = dict(BASE, DISPLAY=display, XAUTHORITY=str(root / "Xauthority"),
               ICED_BACKEND="tiny-skia", RUST_LOG="error", RUST_BACKTRACE="0",
               DBUS_SESSION_BUS_ADDRESS=f"unix:path={root / 'no-session-bus'}")
    env.update({name: str(root / leaf) for name, leaf in PRIVATE.items()})
    return env


def authority_record(cookie):
    # Xauthority binary record: FamilyWild, empty address/display, MIT cookie.
    # -displayfd has not selected a display at this point, so the credential
    # has no fixed display number. Never export it outside this fresh worker.
    require(len(cookie) == 16, "wrong Xauthority cookie size")
    return struct.pack("!H", 65535) + b"".join(
        struct.pack("!H", len(item)) + item
        for item in (b"", b"", b"MIT-MAGIC-COOKIE-1", cookie)
    )


@contextmanager
def own_xvfb(root):
    cloak = root / "Xauthority"
    cloak.write_bytes(authority_record(secrets.token_bytes(16)))
    cloak.chmod(0o600)
    for leaf in PRIVATE.values():
        (root / leaf).mkdir(mode=0o700)
    rd, wr = os.pipe()
    server = None
    try:
        server = LIFE.launch(
            ["Xvfb", "-displayfd", str(wr), "-auth", str(cloak),
             "-screen", "0", "1280x900x24", "-nolisten", "tcp", "-noreset"],
            env=dict(BASE, HOME=str(root / "home")), cwd=root,
            pass_fds=(wr,), stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        os.close(wr)
        wr = None
        LIFE.checkpoint()
        number = b""
        deadline = time.monotonic() + 12
        while b"\n" not in number:
            remain = deadline - time.monotonic()
            require(remain > 0 and LIFE.alive(server), "private Xvfb did not start")
            readable, _, _ = select.select([rd], [], [], remain)
            require(bool(readable), "private Xvfb displayfd timed out")
            chunk = os.read(rd, 16)
            require(bool(chunk), "private Xvfb closed displayfd")
            number += chunk
            require(len(number) <= 8, "bad private displayfd")
        require(re.fullmatch(rb"[0-9]{1,6}\n", number), "invalid Xvfb display id")
        display = ":" + number.strip().decode("ascii")
        witness = root / "display"
        witness.write_text(display, encoding="ascii")
        witness.chmod(0o600)
        env = sealed_env(root, display)
        def xcall(command, *, timeout=4):
            require(LIFE.alive(server), "private Xvfb stopped")
            return run(command, timeout=timeout, env=env)
        xcall(["xdpyinfo"])
        yield env, xcall
    finally:
        os.close(rd)
        if wr is not None:
            os.close(wr)
        if server is not None:
            LIFE.cleanup([server])


def client_size(xcall, window, pid):
    require(window.isascii() and window.isdigit(), "expected numeric X client ID")
    observed_pid = xcall(["xdotool", "getwindowpid", window]).decode().strip()
    require(observed_pid == str(pid), "X client PID changed or mismatched")
    raw = xcall(["xdotool", "getwindowgeometry", "--shell", window]).decode()
    values = dict(line.split("=", 1) for line in raw.splitlines() if "=" in line)
    require(values.get("WINDOW") == window, "geometry from wrong X client")
    w, h = int(values["WIDTH"]), int(values["HEIGHT"])
    require(256 <= w <= 1280 and 256 <= h <= 900, "unexpected X client dimensions")
    return w, h


def find_window(proc, xcall):
    return xcall(["xdotool", "search", "--all", "--onlyvisible", "--name", "--pid",
                  str(proc.pid), TITLE]).decode().split()


def await_window(proc, xcall):
    deadline = time.monotonic() + 14
    while time.monotonic() < deadline:
        require(LIFE.alive(proc), "app exited before visible QA window")
        try:
            agree = find_window(proc, xcall)
        except subprocess.CalledProcessError as err:
            if err.returncode != 1:
                raise
            agree = []
        if len(agree) == 1:
            window = agree[0]
            return window, client_size(xcall, window, proc.pid)
        time.sleep(0.15)
    raise RuntimeError("no unique visible X client owned by the QA process")


def confirm(proc, xcall, window, size):
    require(LIFE.alive(proc), "QA app is no longer running")
    require(find_window(proc, xcall) == [window], "visible QA XID no longer unique")
    require(client_size(xcall, window, proc.pid) == size, "QA client changed size")


def focus_then_dismiss(proc, xcall, window, size):
    # A mapped window is not necessarily the X server's keyboard-focus
    # window, especially under bare Xvfb without a window manager. Winit
    # routes keyboard input using its focused window, not the capture XID.
    confirm(proc, xcall, window, size)
    xcall(["xdotool", "windowfocus", "--sync", window])
    confirm(proc, xcall, window, size)
    focused = xcall(["xdotool", "getwindowfocus", "-f"]).decode("ascii").strip()
    require(focused == window, "owned QA client did not receive X11 keyboard focus")
    # Keep XID-targeted input and the private-display xcall; no fallback.
    xcall(["xdotool", "key", "--window", window, "Escape"])


def await_phase(proc, xcall, window, size, phase, *, consecutive=2, within=12):
    deadline = time.monotonic() + within
    streak = 0
    while time.monotonic() < deadline:
        confirm(proc, xcall, window, size)
        png = xcall(["import", "-window", window, "png:-"])
        require(png[:8] == b"\x89PNG\r\n\x1a\n" and png[12:16] == b"IHDR",
                "not a whole-client PNG")
        require(struct.unpack("!II", png[16:24]) == size, "PNG does not match X client dimensions")
        confirm(proc, xcall, window, size)
        streak = streak + 1 if phase_matches(png, size, phase) else 0
        if streak >= consecutive:
            return png, time.monotonic()
        time.sleep(0.10)
    raise RuntimeError(f"missing positive visible phase: {phase}")


def visual(binary, out, channels):
    capability(("Xvfb", "xdpyinfo", "xdotool", "import", "convert"))
    out.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="wa-media-qa-") as path:
        root = Path(path).resolve()
        clip = generate(root, channels)
        with own_xvfb(root) as (env, xcall):
            proc = LIFE.launch(
                [str(binary), "--demo", "--qa-media-window", "--data-dir", str(root / "profile")],
                env=env, cwd=root, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            started = time.monotonic()
            try:
                LIFE.checkpoint()
                window, size = await_window(proc, xcall)
                markers = {}
                for color in ("red", "cyan"):
                    png, observed = await_phase(proc, xcall, window, size, color)
                    (out / f"viewer-{color}.png").write_bytes(png)
                    markers[color] = round((observed - started) * 1000)
                focus_then_dismiss(proc, xcall, window, size)
                restored, observed = await_phase(
                    proc, xcall, window, size, "chat-restored", consecutive=3, within=5,
                )
                (out / "chat-restored.png").write_bytes(restored)
                confirm(proc, xcall, window, size)
                with binary.open("rb") as artifact:
                    binary_hash = hashlib.file_digest(artifact, "sha256").hexdigest()
                meta = {
                    "scope": "isolated Xvfb client pixels; AAC flow and physical audio not tested",
                    "audio_fixture_channels": channels,
                    "fixture_sha256": hashlib.sha256(clip.read_bytes()).hexdigest(),
                    "binary_sha256": binary_hash,
                    "client_xid": window,
                    "app_pid": proc.pid,
                    "window_and_png_size": size,
                    "red_observed_ms": markers["red"],
                    "cyan_observed_ms": markers["cyan"],
                    "chat_restored_observed_ms": round((observed - started) * 1000),
                }
                (out / "evidence.json").write_text(json.dumps(meta, indent=2) + "\n")
            finally:
                LIFE.cleanup([proc])


FAKE_CHILD = r"""
import signal
import subprocess
import sys
flag = sys.argv[1]
if flag == "descendant":
    child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)"])
    def finish(_sig, _frame):
        child.wait(timeout=1)
        raise SystemExit(0)
    signal.signal(signal.SIGTERM, finish)
    print(child.pid, flush=True)
else:
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    print(0, flush=True)
signal.pause()
"""


def cleanup_fixture_worker():
    owned = []
    for kind in ("descendant", "stubborn"):
        proc = LIFE.launch([sys.executable, "-c", FAKE_CHILD, kind],
                           env=BASE, stdout=subprocess.PIPE, text=True)
        LIFE.checkpoint()
        ready, _, _ = select.select([proc.stdout], [], [], 4)
        require(bool(ready), "fake child failed to start")
        pid = int(proc.stdout.readline().strip())
        owned.append(proc.pid)
        if pid:
            owned.append(pid)
    print(json.dumps(owned), flush=True)
    while True:
        signal.pause()


def pid_exists(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


def test_cleanup_signals():
    sentinel = LIFE.launch([sys.executable, "-c", "import time; time.sleep(30)"], env=BASE)
    try:
        for sig in (signal.SIGTERM, signal.SIGINT):
            fixture = LIFE.launch(
                [sys.executable, "-O", __file__, "--cleanup-fixture-worker"],
                env=BASE, stdout=subprocess.PIPE, text=True,
            )
            try:
                ready, _, _ = select.select([fixture.stdout], [], [], 4)
                require(bool(ready), "fixture workers did not report ownership")
                pids = json.loads(fixture.stdout.readline())
                require(len(pids) == 3 and all(pid_exists(pid) for pid in pids),
                        "fixture must include two leaders and one descendant")
                os.kill(fixture.pid, sig)
                start = time.monotonic()
                while LIFE.alive(fixture) and time.monotonic() - start < 5:
                    time.sleep(0.025)
                require(not LIFE.alive(fixture), "fixture supervisor did not stop by deadline")
                # OS-backed check: fake app, X server, and a descendant must
                # all be gone, including their PID entries, not only sleeping.
                require(not any(pid_exists(pid) for pid in pids), "leaked owned QA process")
                info = os.waitid(os.P_PID, fixture.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT)
                require(info.si_status == 128 + int(sig), "lost original termination signal")
                require(LIFE.alive(sentinel), "signalled an unrelated process group")
                print(f"{sig.name}: both fake leaders and descendant cleaned; unrelated session untouched")
            finally:
                LIFE.cleanup([fixture])
    finally:
        LIFE.cleanup([sentinel])


def self_test():
    test_cleanup_signals()
    # Safe fixture test; does not touch the caller's X server even for errors.
    capability(("convert",))
    cookie = bytes(range(16))
    require(authority_record(cookie).hex() ==
            "ffff0000000000124d49542d4d414749432d434f4f4b49452d310010000102030405060708090a0b0c0d0e0f",
            "X auth binary format changed")
    saved = dict(os.environ)
    try:
        os.environ.update(DISPLAY=":98", XAUTHORITY="/caller/path",
                          WAYLAND_DISPLAY="caller", XDG_CONFIG_HOME="/caller/cfg")
        env = sealed_env(Path("/owned"), ":14")
        require(env["DISPLAY"] == ":14" and env["XAUTHORITY"] == "/owned/Xauthority"
                and env["XDG_CONFIG_HOME"] == "/owned/config" and "WAYLAND_DISPLAY" not in env
                and all("/caller/" not in value for value in env.values()),
                "inherited desktop environment")
    finally:
        os.environ.clear()
        os.environ.update(saved)
    def mock_x(args):
        if args[1] == "getwindowpid":
            return b"77\n"
        return b"WINDOW=123\nX=7\nY=9\nWIDTH=640\nHEIGHT=480\n"
    require(client_size(mock_x, "123", 77) == (640, 480), "missed positive X identity")
    for xid, pid in (("123", 9), ("999", 77), ("invalid", 77)):
        try:
            client_size(mock_x, xid, pid)
        except RuntimeError:
            pass
        else:
            raise RuntimeError("incorrect XID or PID accepted")
    size = (256, 256)
    for colors, expected in (
        (("gold", "violet"), True), (("violet", "gold"), False),
        (("gold", "gold"), False), (("none", "none"), False),
    ):
        commands = ["convert", "-size", "256x256", "xc:#161616"]
        for color, geom in zip(colors, ("rectangle 0,0 126,27", "rectangle 129,0 255,27")):
            if color != "none":
                commands += ["-fill", {"gold": "#ffb400", "violet": "#a617d8"}[color], "-draw", geom]
        png = run([*commands, "png:-"])
        require(phase_matches(png, size, "chat-restored") == expected, "wrong chat witness acceptance")
    for channels in (1, 2):
        with tempfile.TemporaryDirectory(prefix="wa-media-qa-") as path:
            clip = generate(Path(path), channels)
            for position, expected in ((1, "red"), (5, "cyan")):
                raw = run(["ffmpeg", "-nostdin", "-loglevel", "error", "-ss", str(position),
                           "-i", str(clip), "-frames:v", "1", "-vf", "crop=32:32",
                           "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
                require(matches(raw, expected, 32, 32), f"bad decoded {expected} marker")
            print(f"{channels} channel(s): validated fixture {hashlib.sha256(clip.read_bytes()).hexdigest()}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--channels", type=int, choices=(1, 2), default=2)
    parser.add_argument("--cleanup-fixture-worker", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.cleanup_fixture_worker:
        cleanup_fixture_worker()
        return
    capability(("ffmpeg", "ffprobe"))
    if args.self_test:
        self_test()
    elif args.binary and args.output:
        visual(args.binary.resolve(strict=True), args.output, args.channels)
    else:
        parser.error("supply --self-test or --binary and --output")


if __name__ == "__main__":
    # Set before any subprocess creation. Repeat signals do not end finally.
    for term in (signal.SIGTERM, signal.SIGINT):
        signal.signal(term, LIFE.handle)
    try:
        main()
        LIFE.checkpoint()
    except Shutdown:
        pass
    finally:
        LIFE.cleanup()
    if LIFE.requested is not None:
        raise SystemExit(128 + int(LIFE.requested))
