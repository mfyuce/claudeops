"""watch.Keys, GERÇEK Python, gerçek pty. stdin {"steps": [...]}: adım = ["state"] | ["pt", bool] | ["write", "hex"] | ["read", n] | ["exit"].
Çıktı: her adım için sonuç (state = [iflag, lflag, cc[VMIN], cc[VTIME]] ve ISIG/ECHO/ICANON bitleri)."""
import json, os, pty, sys, termios, time
sys.dont_write_bytecode = True
from claudeops.commands import watch as w
spec = json.load(sys.stdin)
master, slave = pty.openpty()
stream = os.fdopen(os.dup(slave), "r")
before = termios.tcgetattr(slave)
def st():
    a = termios.tcgetattr(slave)
    return [a[0], a[3], a[6][termios.VMIN] if isinstance(a[6][termios.VMIN], int) else ord(a[6][termios.VMIN]),
            a[6][termios.VTIME] if isinstance(a[6][termios.VTIME], int) else ord(a[6][termios.VTIME])]
keys = w.Keys(stream).__enter__()
out = []
for s in spec["steps"]:
    k = s[0]
    if k == "state": out.append(st())
    elif k == "pt": keys.set_passthrough(s[1]); out.append(st())
    elif k == "write": os.write(master, bytes.fromhex(s[1])); out.append(None)
    elif k == "read":
        got, end = "", time.time() + 1.0
        while len(got) < s[1] and time.time() < end:
            got += keys.poll(); time.sleep(0.005)
        out.append(got)
    elif k == "exit":
        keys.__exit__(None, None, None); out.append(termios.tcgetattr(slave) == before)
print(json.dumps(out, ensure_ascii=True))
