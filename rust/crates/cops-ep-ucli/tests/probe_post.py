import io
import json
import os
import re
import stat
import sys

# Kehanet: GERÇEK `web._Handler.do_POST` (`/api/ucli/ask`, `/api/ucli/checks-mode`: kimlik, K2 kapısı, `ucli_ask`,
# `ucli_checks.set_mode`, `instances`). Dosyalar çağıran tarafından yazılmıştır; her istekten sonra `watch` yollarının
# içeriği (zaman damgası `"at"` normalize) çıktıdadır. Sunucu/soket YOK.
from claudeops import authz
from claudeops.commands import web

spec = json.loads(sys.stdin.read())


class FH(web._Handler):
    def __init__(self, path, body):
        self.path = path
        raw = json.dumps(body).encode("utf-8")
        self.headers = {"Content-Length": str(len(raw))}
        self.rfile = io.BytesIO(raw)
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


# `approvals` POST arka planda `ucli_resume_approval` iş parçacığı başlatır: koşucu yerine çağrı günlüğü (iş parçacığı bitince)
import threading
from claudeops import ucli_client
RESUMES = []
ucli_client.ucli_resume_approval = lambda rk, aid, **kw: RESUMES.append([rk, aid])


# PROC-07: `/api/io/ask` canlı filo taraması yerine spec["live"] = [[cli, ad], ...]
import types
web.find_sessions = lambda *a, **kw: [types.SimpleNamespace(cli=c, name=n) for c, n in spec.get("live") or []]


def snap():
    for t in threading.enumerate():
        if t.name.startswith("ucli-resume-"):
            t.join(10)
    out = {"@resumes": list(RESUMES)}
    for p in spec.get("watch") or []:
        if p.endswith("/"):      # dizin: ad + izin kipi (sıralı); dizinin kendi kipi "."
            try:
                names = sorted(os.listdir(p))
                out[p] = [".:%o" % stat.S_IMODE(os.stat(p).st_mode)] + ["%s:%o" % (n, stat.S_IMODE(os.lstat(os.path.join(p, n)).st_mode)) for n in names]
            except OSError:
                out[p] = None
            continue
        try:
            with open(p, encoding="utf-8") as f:
                out[p] = re.sub(r'"at": "[^"]*"', '"at": "T"', f.read())
        except OSError:
            out[p] = None
    return out


res = []
for r in spec["reqs"]:
    p = r.get("principal")
    authz.LEGACY = authz.Principal(uid=p["uid"], roles=tuple(p.get("roles") or ()), kind=p.get("kind", "human")) if p \
        else authz.Principal(uid="owner", roles=("admin",), kind="legacy")
    h = FH(r["path"] + "?token=tok", r["body"])
    try:
        h.do_POST()
        res.append({"s": h.out["s"], "b": h.wfile.getvalue().decode("utf-8"), "files": snap()})
    except Exception as e:
        res.append({"raised": e.__class__.__name__, "files": snap()})
print(json.dumps(res))
