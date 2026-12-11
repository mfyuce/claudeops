import io
import json
import sys
from types import SimpleNamespace as N

# Kehanet: GERÇEK `web._Handler.do_GET` (web.py `_do_get_inner`: kimlik, K2 kapısı, `/api/ucli/*` ve `/api/io/*` dalları +
# `_io_*`, `ucli_checks`, `ucli_approval`, `ucli_session_opts`, `instances`). Yalnız ağ (hizmet `/models` açıcısı) ve saat
# yamalı; dosyalar (ayar, kayıtlar, günlükler) çağıran tarafından HOME/CLAUDEOPS_DIR altına yazılmıştır, bu betik yalnız okur.
# Sunucu/soket YOK: işleyici `__init__`siz kurulur, `send_*` ve `wfile` yakalanır.
from claudeops import authz, ucli_approval, ucli_session_opts as uso
from claudeops.commands import web

spec = json.loads(sys.stdin.read())
state = {"http": None, "now": 0.0, "calls": []}
uso._time = N(time=lambda: state["now"])
ucli_approval.time = N(time=lambda: state["now"])


class _Resp:
    def __init__(self, body):
        self._b = body

    def __enter__(self):
        return self

    def __exit__(self, *a):
        return False

    def read(self):
        return self._b


def _open(req, timeout):
    state["calls"].append({"url": req.full_url, "headers": sorted([k.lower(), v] for k, v in req.header_items())})
    h = state["http"]
    if not h or h.get("fail"):
        raise OSError("net")
    return _Resp(h["body"].encode("utf-8"))


uso._open_no_redirect = _open

# `freshness(..., git=_git)` varsayılanı tanım anında bağlanır: varsayılan demetini değiştir (alt süreç YOK).
from claudeops import ucli_freshness as uf
_git_map = spec.get("git") or {}
def _fake_git(src, *args):
    return _git_map.get(" ".join(args))
_d = list(uf.freshness.__defaults__)
_d[2] = _fake_git
uf.freshness.__defaults__ = tuple(_d)
uf.uzakgoz_freshness.__defaults__ = (_fake_git,)


class FH(web._Handler):
    def __init__(self, path):
        self.path = path
        self.headers = {}
        self.client_address = ("127.0.0.1", 1)
        self.token = "tok"
        self.wfile = io.BytesIO()
        self.out = {}

    def send_response(self, code, message=None):
        self.out["s"] = code

    def send_header(self, k, v):
        pass

    def end_headers(self):
        pass


res = []
for r in spec["reqs"]:
    state["now"] = r.get("now", 0.0)
    state["http"] = r.get("http")
    state["calls"] = []
    p = r.get("principal")
    authz.LEGACY = authz.Principal(uid=p["uid"], roles=tuple(p.get("roles") or ()), kind=p.get("kind", "human")) if p \
        else authz.Principal(uid="owner", roles=("admin",), kind="legacy")
    h = FH(r["path"] + ("?" + r["query"] + "&" if r.get("query") else "?") + "token=tok")
    try:
        h.do_GET()
        res.append({"s": h.out["s"], "b": h.wfile.getvalue().decode("utf-8"), "calls": state["calls"]})
    except Exception as e:  # yakalanmayan istisna: sunucuda 500/kesik yanıt
        res.append({"raised": e.__class__.__name__})
print(json.dumps(res))
