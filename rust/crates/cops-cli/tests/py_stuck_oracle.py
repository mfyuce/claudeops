"""`cops stuck`un Python tarafı, SAHTE `/proc` üzerinde (tests/stuck.rs). argv: <sahte proc> <stuck argümanları...>.

HOME/CLAUDEOPS_DIR/PATH (sahte tmux) çağırandadır. Gerçek `/proc` okunmaz, hiçbir sürece sinyal gitmez."""
import os
import sys

proc = sys.argv[1]

import psutil  # noqa: E402

psutil.PROCFS_PATH = proc

from claudeops import discovery, paths  # noqa: E402
from claudeops.providers import claude_provider  # noqa: E402


def fields(pid):
    with open(f"{proc}/{int(pid)}/stat", "rb") as f:
        return paths.parse_proc_stat(f.read().decode("utf-8", "replace"))


def alive(pid, sig):
    if sig != 0:
        raise AssertionError("stuck listelemesi sinyal gönderemez")
    if not os.path.isdir(f"{proc}/{pid}"):
        raise ProcessLookupError(pid)


_readlink = os.readlink


def readlink(path, *a, **k):
    if isinstance(path, str) and path.startswith("/proc/"):
        path = proc + path[len("/proc"):]
    return _readlink(path, *a, **k)


paths.proc_stat_fields = claude_provider.proc_stat_fields = discovery.proc_stat_fields = fields
os.kill = alive
os.readlink = readlink

from claudeops.cli import main  # noqa: E402

sys.exit(main(["stuck", *sys.argv[2:]]))
