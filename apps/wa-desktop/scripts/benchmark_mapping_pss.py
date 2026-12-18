"""Optional Linux mapping hints for the isolated Desktop Benchmark child.

The labels describe backing names, not allocators or GPU residency. Never
export the process's mapped paths, addresses, inodes, or descriptor names.
"""

from collections import Counter
import os
from pathlib import Path
import re
from threading import Event, Thread
from time import monotonic


_HEADER = re.compile(r"^[0-9a-f]+-[0-9a-f]+\s+[rwxps-]{4}\s+[0-9a-f]+\s+[0-9a-f]+:[0-9a-f]+\s+\d+(?:\s+(.*))?$")
_PSS = re.compile(r"^Pss:\s+(\d+) kB$")
_LIMIT = 16 * 1024 * 1024


def _bucket(name):
    name = name.removesuffix(" (deleted)")
    if name.startswith("/memfd:"):
        tag = name[7:]
        # Mesa 25.2.8 llvmpipe lp_screen.c / lp_texture.c backing labels.
        # This is an exact allowlist, not proof of which code allocated a map.
        if tag in {"allocation fd", "lp_dma_buf", "llvmpipe memory fd"}:
            return "llvmpipe-named-memfd"
        if tag.lower() in {"llvmpipe", "lavapipe", "mesa", "mesa-shared"}:
            return "graphics-named-memfd"
        return "other-memfd"
    if name.startswith(("/dev/zero", "/dev/shm/", "/SYSV", "[anon_shmem:")):
        return "shared-looking"
    if name.startswith("/dev/dri/"):
        return "dri-device"
    return "file-or-other" if name.startswith("/") else "anonymous-or-kernel"


def mapping_pss(lines):
    totals = Counter()
    bucket = None
    counted = False
    for line in lines:
        match = _HEADER.fullmatch(line)
        if match:
            if bucket is not None and not counted:
                raise ValueError("mapping without PSS")
            bucket = _bucket(match[1] or "")
            counted = False
        elif pss := _PSS.fullmatch(line):
            if bucket is None or counted:
                raise ValueError("unexpected mapping PSS")
            totals[bucket] += int(pss[1])
            counted = True
    if not counted or not totals:
        raise ValueError("incomplete mapping PSS")
    return dict(totals)


def _snapshot(parent, binary):
    root = Path("/proc") / str(parent)
    children = (root / "task" / str(parent) / "children").read_text().split()
    if len(children) != 1 or not children[0].isascii() or not children[0].isdigit():
        raise ValueError("expected one native child")
    app = Path("/proc") / children[0]
    if not os.path.samefile(app / "exe", binary):
        raise ValueError("unexpected child executable")
    with (app / "smaps").open("rb") as stream:
        data = stream.read(_LIMIT + 1)
    if len(data) > _LIMIT or not data.endswith(b"\n"):
        raise ValueError("incomplete mapping snapshot")
    return mapping_pss(data.decode(errors="replace").splitlines())


class Attribution:
    def __init__(self, parent, binary):
        self.samples = []
        self.stop = Event()
        self.worker = Thread(target=self._run, args=(parent, binary), daemon=True)
        self.worker.start()

    def _run(self, parent, binary):
        start = monotonic()
        # Measured from observer start, not exact tour phase boundaries.
        for due in (8, 32, 42, 46, 50, 76, 145):
            if self.stop.wait(max(0, start + due - monotonic())):
                return
            at = monotonic()
            try:
                totals = _snapshot(parent, binary)
            except (OSError, ValueError):
                totals = None
            self.samples.append((at - start, monotonic() - at, totals))

    def finish(self):
        self.stop.set()
        self.worker.join(timeout=2)
        if self.worker.is_alive():
            return []
        return self.samples
