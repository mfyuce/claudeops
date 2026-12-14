#!/usr/bin/env python3
"""D3 kehaneti (docs/rs-c9.md): `web_review._execute` sonuç kararı. GERÇEK `_execute` sahte süreçle (popen yamalı, bağımsız kip YOK)
koşar; `rv.update_pair`/`set_block`/`add_findings`, `_write_lesson`, `sw.log_event`, `evren_scale.note_if_capacity` çağrıları yakalanır;
rapor, hata günlüğü, `.usage.jsonl`, kurtarılan taslak/partial/bulgu dosyaları ve `.io.jsonl` okunur. Python DEĞİŞMEZ; çıktı
`fixtures/outcome.json`. Ağ yok (sahte süreç, gerçek ikili çözülmez), saat sabit, TZ=UTC, gerçek yollar `@ROOT@`a normalize.
Kullanım: `PYTHONHASHSEED=0 python3 -I parity/outcome_golden.py [--check]`. Mutlak tarih ("try again at") KULLANILMAZ (yerel saat dilimine bağlı)."""
import json, os, site, subprocess, sys
from types import SimpleNamespace as NS
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
TMP = env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
CHECK = "--check" in sys.argv
from claudeops import review as rv  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_review as wr  # noqa: E402

ROOT = os.path.realpath(os.path.join(TMP, "out"))
os.makedirs(ROOT)
NOW = 1797000000.5            # 2026-12-11 13:20 UTC (ay sonuna yakın DEĞİL; aylık engel 2027-01-01 00:00)
SK = "sk-" + "Zz9Yy8Xx7Ww6Vv5Uu4Tt3Ss2"          # sahte
DSN = "postgres://app:Sup3rS3cretPw@db.local:5432/x"
REP = "## R-1 | P2 | a.py:3 | Başlık\nGövde metni var.\n"
REP2 = REP + "\n## R-2 | P3 | b.py | İkinci\nİkinci gövde ğüşiöç.\n"
BODYLESS = "## R-1 | P1 | a.py | b\n\n"
NOFIND = "BULGU YOK\n"
INCOMPLETE = "Tool-call budget was exhausted before the review finished. İnceleme tamamlanmadı.\n"
DAILY = "Error: daily_token_limit_exceeded for this key"
MONTHLY = "You exceeded your monthly quota for this plan; daily token limit"
USAGE = "You've hit your usage limit. Resets in 2h30m."
RESOURCE = "RESOURCE_EXHAUSTED: Individual quota reached for gemini-3-pro. Resets in 5h10m."
CAP = "model_capacity_exhausted: upstream 503"
CLAUDE = lambda r, **k: json.dumps({"type": "result", "result": r, "usage": {"input_tokens": 100, "output_tokens": 50,  # noqa: E731
                                                                          "cache_read_input_tokens": 30, "cache_creation_input_tokens": 5},
                                    "duration_ms": 12345, "total_cost_usd": 0.0123, **k})

CALLS = {}
S = []


def sc(name, mode, out="", err="", rc=0, **kw):
    d = dict(name=name, mode=mode, model=kw.pop("model", {"agy": "gemini-3-pro-high", "evren": "glm-5.3", "claude": "claude-sonnet-5-5",
                                                          "codex": "gpt-5.5", "copilot": "gpt-5-mini", "anthropic": "claude-haiku-4-5"}[mode]),
             out=out, err=err, rc=rc, timed_out=kw.pop("timed_out", False), cancelled=kw.pop("cancelled", False),
             timeout_minutes=kw.pop("timeout_minutes", 45), prompt=kw.pop("prompt", ""), files=kw.pop("files", {}),
             agy_log=kw.pop("agy_log", ""), copilot_reset=kw.pop("copilot_reset", None))
    assert not kw, kw
    S.append(d)


class FakeProc:
    def __init__(self, d):
        self.returncode, self.pid, self._o, self._e, self._t, self._n = d["rc"], None, d["out"], d["err"], d["timed_out"], 0

    def communicate(self, timeout=None):
        self._n += 1
        if self._t and self._n == 1:
            raise subprocess.TimeoutExpired("fake", timeout)
        return self._o, self._e

    def wait(self, timeout=None):
        return self.returncode

    def poll(self):
        return self.returncode


CUR = [ROOT]


def norm(x):
    if isinstance(x, str):
        return x.replace(CUR[0], "@ROOT@").replace(ROOT, "@ROOT@")
    if isinstance(x, (list, tuple)):
        return [norm(i) for i in x]
    if isinstance(x, dict):
        return {k: norm(v) for k, v in x.items()}
    return x


def rd(p):
    try:
        return open(p, "rb").read().decode("utf-8")
    except OSError:
        return None


def execute(i, d):
    base = os.path.join(ROOT, f"s{i}")
    os.makedirs(base)
    CUR[0] = base
    path = os.path.join(base, "20261211132000.md")
    stem = path[:-3]
    f = d["files"]
    if "draft" in f:
        open(stem + ".model.md", "w", encoding="utf-8", newline="").write(f["draft"])
    if "partial" in f:
        open(stem + ".partial.json", "w", encoding="utf-8", newline="").write(f["partial"])
    for n, t in f.get("findings", []):
        open(f"{stem}.f{n:02d}.md", "w", encoding="utf-8", newline="").write(t)
    slug = "m1"
    target = rv.ReviewTarget(d["mode"], d["model"], slug)
    job = wr._Job(target.key)
    job.cancelled = d["cancelled"]
    job.prompt = d["prompt"]
    wr._JOBS[target.key] = job
    cfg = NS(review_timeout_minutes=d["timeout_minutes"])
    proc = FakeProc(d)
    rec = {"update_pair": [], "set_block": [], "add_findings": [], "lesson": [], "skipped": [], "note": []}

    def upd(paths, project, t, **fields):
        rec["update_pair"].append(norm([[k, v] for k, v in fields.items()]))   # sıra korunur
        return {}

    def sblock(paths, key, until, reason=""):
        rec["set_block"].append([key, until, reason])

    def addf(paths, project, review_file, parsed):
        rec["add_findings"].append([norm(review_file), parsed])
        return []

    def lesson(p, project, t, status, error, learned=()):
        rec["lesson"].append([project, status, error, list(learned)])

    def logev(event, *, paths=None, **data):
        if event == "review_lesson_skipped_provider":
            rec["skipped"].append([data.get("status")])

    cq = (lambda t: (0.0, d["copilot_reset"], "x")) if d["copilot_reset"] is not None else (lambda t: None)
    with mock.patch.object(rv, "update_pair", upd), mock.patch.object(rv, "set_block", sblock), \
            mock.patch.object(rv, "add_findings", addf), mock.patch.object(wr, "_write_lesson", lesson), \
            mock.patch.object(sw, "log_event", logev), \
            mock.patch.object(wr.evren_scale, "note_if_capacity", lambda t, now=None: rec["note"].append(t)), \
            mock.patch.object(wr, "copilot_quota_info", cq), \
            mock.patch.object(wr, "_first_new_agy_log", lambda *a, **k: d["agy_log"]), \
            mock.patch.object(wr, "_agy_log_names", lambda *a, **k: frozenset()):
        wr._execute(job, "default", cfg, "proj", target, ["fake"], {}, base, path, NOW, lambda *a, **k: proc, "/nonexistent-agy", lambda: NOW)
    assert target.key not in wr._JOBS
    res = {"slug": slug, "target_key": target.key, "ucli": d["mode"] in rv.UCLI_MODES}
    res.update(norm(rec))
    res["report"] = rd(path)
    res["error_file"] = rd(stem + ".error.txt")
    res["usage_file"] = rd(stem + ".usage.jsonl")
    res["io"] = norm(rd(stem + ".io.jsonl"))
    res["draft_after"] = rd(stem + ".model.md")
    res["partial_after"] = rd(stem + ".partial.json")
    res["findings_after"] = [rd(f"{stem}.f{n:02d}.md") for n, _ in f.get("findings", [])]
    return res


# ── senaryolar ───────────────────────────────────────────────────────────────
# claude
sc("claude done", "claude", CLAUDE(REP))
sc("claude done iki bulgu", "claude", CLAUDE(REP2), prompt="incele lütfen")
sc("claude liste çıktısı", "claude", json.dumps([{"type": "system"}, {"type": "result", "result": REP, "usage": {"input_tokens": 1}}]))
sc("claude is_error rapor başlığı", "claude", CLAUDE(REP, is_error=True))
sc("claude is_error ileti", "claude", CLAUDE("API Error: 500 overloaded", is_error=True))
sc("claude is_error ileti boş", "claude", json.dumps({"type": "result", "result": "", "is_error": True, "usage": {"input_tokens": 1}}))
sc("claude rc1 stderr", "claude", CLAUDE(REP), "boom: bir şey ters gitti", rc=1)
sc("claude rc1 boş", "claude", "", "", rc=1)
sc("claude rc negatif", "claude", "", "killed", rc=-15)
sc("claude rc yok", "claude", CLAUDE(REP), rc=None)
sc("claude bulgu yok", "claude", CLAUDE(NOFIND))
sc("claude eksik rapor", "claude", CLAUDE(INCOMPLETE))
sc("claude bozuk json ham metin", "claude", REP)
sc("claude günlük limit", "claude", "", DAILY, rc=1)
sc("claude aylık limit", "claude", "", MONTHLY, rc=1)
sc("claude kullanım limiti kısa banner rc0", "claude", USAGE, "", rc=0)
sc("claude kota doldu stderr", "claude", "", RESOURCE, rc=1)
sc("claude kullanım yok", "claude", json.dumps({"type": "result", "result": REP}))
sc("claude duration yok maliyet bool", "claude", json.dumps({"type": "result", "result": REP, "usage": {"input_tokens": 3, "output_tokens": -1,
                                                                                                   "cache_read_input_tokens": 2.9},
                                                              "total_cost_usd": True}))
sc("claude maliyet tamsayı", "claude", json.dumps({"type": "result", "result": REP, "usage": {"input_tokens": 3}, "total_cost_usd": 2,
                                                  "duration_ms": "1500"}))
sc("claude sır hata ve metinde", "claude", CLAUDE(REP + "anahtar " + SK + "\n"), "stderr " + SK + " sızdı", rc=2)
sc("claude duration ValueError", "claude", json.dumps({"type": "result", "result": REP, "usage": {"input_tokens": 1}, "duration_ms": "abc"}))
sc("claude duration TypeError", "claude", json.dumps({"type": "result", "result": REP, "usage": {"input_tokens": 1}, "duration_ms": [1]}))
# codex
sc("codex done tokens", "codex", REP, "tokens used\n12,345\n")
sc("codex tokens ayraçlı", "codex", REP, "x\ntokens used: 1.234.567 sonra", )
sc("codex iki tokens son kazanır", "codex", REP, "tokens used 10\nÇ tokens used\n20")
sc("codex kullanım limiti kısa banner", "codex", "", USAGE, rc=1)
sc("codex stdout banner rc0", "codex", USAGE, "", rc=0)
sc("codex rc1 metin", "codex", REP, "hata", rc=1)
sc("codex tokens yok", "codex", REP, "yok")
sc("codex uzun stdout limit sözcüğü yok sayılır", "codex", "çok uzun " * 200 + USAGE, "", rc=0)
# copilot
sc("copilot done", "copilot", REP)
sc("copilot kota banner rc0 limit", "copilot", USAGE, "", rc=0)
sc("copilot kota gerçek reset", "copilot", "", USAGE, rc=1, copilot_reset=NOW + 7200.0)
sc("copilot reset geçmişte yok sayılır", "copilot", "", USAGE, rc=1, copilot_reset=NOW - 5.0)
sc("copilot aylık limit reset", "copilot", "", MONTHLY, rc=1, copilot_reset=NOW + 99.0)
sc("copilot günlük limit", "copilot", "", DAILY, rc=1)
sc("copilot günlük limit gerçek reset", "copilot", "", DAILY, rc=1, copilot_reset=NOW + 500.0)
sc("copilot günlük limit geçmiş reset", "copilot", "", DAILY, rc=1, copilot_reset=NOW - 500.0)
sc("copilot rc1 hata", "copilot", "", "bozuk", rc=1)
# agy
sc("agy etiket uyuşur", "agy", REP, agy_log='x\nPropagating selected model override model=a label="gemini-3-pro-high" y\n')
sc("agy etiket büyük küçük harf", "agy", REP, agy_log="Propagating selected model override label=Gemini_3_Pro_High\n")
sc("agy etiket uyuşmaz", "agy", REP, agy_log='Propagating selected model override label="gemini-3-flash"\n')
sc("agy etiket yok", "agy", REP, agy_log="")
sc("agy etiket sonuncu kazanır", "agy", REP, agy_log='Propagating selected model override label="x"\nPropagating selected model override label="gemini-3-pro-high"\n')
sc("agy partial etiket uyuşur", "agy", REP, "uyarı", rc=1, agy_log='Propagating selected model override label="gemini-3-pro-high"\n')
sc("agy partial etiket uyuşmaz", "agy", REP, "uyarı", rc=1, agy_log='Propagating selected model override label="other"\n')
sc("agy hata etiket denetlenmez", "agy", "", "yok", rc=1, agy_log='Propagating selected model override label="other"\n')
sc("agy limit", "agy", "", RESOURCE, rc=1)
sc("agy bulgu yok", "agy", NOFIND, agy_log='Propagating selected model override label="gemini-3-pro-high"\n')
# evren
sc("evren done", "evren", json.dumps({"answer": REP}), prompt="Aşağıdaki depoyu incele\nçok satır")
sc("evren answer boş", "evren", json.dumps({"answer": ""}))
sc("evren json hata", "evren", json.dumps({"error": "bad request: context"}), rc=1)
sc("evren json hata nesne", "evren", json.dumps({"error": {"code": 7, "msg": "x"}}), rc=1)
sc("evren json olmayan stdout", "evren", "düz metin cevap", rc=1)
sc("evren json liste", "evren", json.dumps([1, 2]), rc=0)
sc("evren kapasite jerr retry", "evren", json.dumps({"error": CAP}), rc=1)
sc("evren kapasite retry-after", "evren", json.dumps({"error": "429 Too Many Requests. Retry-After: 600"}), rc=1)
sc("evren kapasite retry-after sınırlar", "evren", json.dumps({"error": "rate limit; retry after 9999"}), rc=1)
sc("evren kapasite stderr kısa", "evren", "", "UnifiedCLI: model endpoint returned HTTP 503 (try again)\n", rc=1)
sc("evren kapasite stderr bildirim satırı uzun", "evren", "", "UnifiedCLI tool: x\n" + "dolgu\n" * 300 +
   "UnifiedCLI: model endpoint rate-limited (HTTP 429) waiting\n", rc=1)
sc("evren kapasite metin varken retry yok", "evren", json.dumps({"error": CAP, "answer": REP}), rc=1)
sc("evren kapasite zaman aşımı retry yok", "evren", json.dumps({"error": CAP}), rc=1, timed_out=True)
sc("evren kapasite uzun hata kesilir", "evren", json.dumps({"error": CAP + " " + "x" * 400}), rc=1)
sc("evren sağlayıcı hatası ders yok", "evren", json.dumps({"error": "502 Bad Gateway from upstream"}), rc=1)
sc("evren istek ulaşmadan ders yok", "evren", json.dumps({"error": "connection reset before any request reached the server"}), rc=1)
sc("evren kısa hata ders yazılır", "evren", json.dumps({"error": "tool loop exceeded"}), rc=1)
sc("evren gövdesiz rapor ders", "evren", json.dumps({"answer": BODYLESS}), rc=0)
sc("evren gövdesiz rapor sağlayıcı hatası da ders", "evren", json.dumps({"answer": BODYLESS}), "429 Too Many Requests", rc=0)
sc("evren zaman aşımı boş ders", "evren", "", "", rc=-15, timed_out=True)
sc("evren zaman aşımı akış ham metin", "evren", "", "bir sürü düşünce\nikinci satır\n", rc=-15, timed_out=True, timeout_minutes=2)
sc("evren zaman aşımı akış rapor", "evren", "", "ön söz\n## R-1 | P2 | x.py | başlık\nakışta gelen gövde\n", rc=-15, timed_out=True)
sc("evren zaman aşımı akış rapor ders yok", "evren", "", "## R-1 | P2 | x.py | başlık\ngövde", rc=-15, timed_out=True)
sc("evren akış raporu kurtarılır", "evren", "", "UnifiedCLI model: düşünüyor\n## R-1 | P1 | a.py | t\nkurtarılan gövde\n", rc=1)
sc("evren taslak kurtarılır", "evren", json.dumps({"error": "x"}), rc=1, files={"draft": REP2})
sc("evren taslak stdout raporu baskın", "evren", json.dumps({"answer": REP}), files={"draft": REP2})
sc("evren taslak rapor başlıksız bulgu dosyası", "evren", "", rc=1, files={"draft": "not yet", "findings": [(1, REP)]})
sc("evren bulgu dosyaları", "evren", "", rc=1, files={"findings": [(2, "## R-2 | P3 | b | y\nikinci\n"), (1, REP)]})
sc("evren bulgu dosyası CRLF ve sır", "evren", "", rc=1, files={"findings": [(1, "## R-1 | P2 | a | t\r\ngövde " + SK + "\r\n")]})
sc("evren taslak CRLF", "evren", json.dumps({"error": "x"}), rc=1, files={"draft": "## R-1 | P2 | a | t\r\ngövde\r\n"})
sc("evren partial dosyası", "evren", "", rc=1, timed_out=True, files={"partial": json.dumps({"assistant_text": REP})})
sc("evren partial rapor başlığı yok", "evren", "", rc=1, files={"partial": json.dumps({"assistant_text": "yalnız düşünce"})})
sc("evren partial bozuk json", "evren", "", rc=1, files={"partial": "{bozuk"})
sc("evren partial sır maskelenir", "evren", "", rc=1, files={"partial": json.dumps({"assistant_text": REP + "\nkey " + SK})})
sc("evren partial_turn", "evren", json.dumps({"error": "kesildi", "partial_turn": {"assistant_text": REP}}), rc=1)
sc("evren partial_turn dize", "evren", json.dumps({"error": "kesildi", "partial_turn": REP}), rc=1)
sc("evren partial_turn answer anahtarı", "evren", json.dumps({"error": "k", "partial_turn": {"assistant_text": "", "answer": "yarım"}}), rc=1)
sc("evren günlük limit", "evren", json.dumps({"error": DAILY}), rc=1)
sc("evren aylık limit", "evren", json.dumps({"error": MONTHLY}), rc=1)
sc("evren kota model anahtarı", "evren", json.dumps({"error": RESOURCE}), rc=1)
sc("evren kullanım limiti mod anahtarı", "evren", json.dumps({"error": USAGE}), rc=1)
sc("evren iptal metin yok", "evren", "", rc=-15, cancelled=True)
sc("evren iptal akış raporu", "evren", "", "## R-1 | P2 | x | t\nyarım\n", rc=-15, cancelled=True)
sc("evren dsn parolası akışta öğrenilir", "evren", "", "UnifiedCLI tool: psql " + DSN + "\nhata: " + DSN.split(":")[2].split("@")[0] + " yanlış\n", rc=1)
sc("evren jerr ve metin partial", "evren", json.dumps({"error": "yarıda kesildi", "answer": REP}), rc=0)
sc("evren eksik rapor", "evren", json.dumps({"answer": INCOMPLETE}))
sc("evren bulgu yok", "evren", json.dumps({"answer": NOFIND}))
sc("evren rc1 metin partial", "evren", json.dumps({"answer": REP}), "hata", rc=1)
sc("evren zaman aşımı metin partial", "evren", json.dumps({"answer": REP}), rc=0, timed_out=True)
sc("evren zaman aşımı süre kısa", "evren", "", rc=0, timed_out=True, timeout_minutes=0.01)
sc("evren zaman aşımı 90 sn", "evren", json.dumps({"answer": REP}), rc=0, timed_out=True, timeout_minutes=1.5)
# anthropic
sc("anthropic done", "anthropic", json.dumps({"answer": REP}))
sc("anthropic kapasite retry yok", "anthropic", json.dumps({"error": CAP}), rc=1)
sc("anthropic sağlayıcı hatası", "anthropic", json.dumps({"error": "overloaded_error: try later"}), rc=1)
sc("anthropic gövdesiz", "anthropic", json.dumps({"answer": BODYLESS}))
sc("anthropic taslak", "anthropic", json.dumps({"error": "x"}), rc=1, files={"draft": REP})
sc("anthropic günlük limit", "anthropic", json.dumps({"error": DAILY}), rc=1)
# ortak: tüm modlar
for m in ("agy", "claude", "codex", "copilot", "evren", "anthropic"):
    body = {"claude": CLAUDE(REP), "evren": json.dumps({"answer": REP}), "anthropic": json.dumps({"answer": REP})}.get(m, REP)
    sc(f"{m} iptal metinle", m, body, "", rc=-15, cancelled=True)
    sc(f"{m} iptal metinsiz", m, "", "", rc=-15, cancelled=True)
    sc(f"{m} zaman aşımı metinle", m, body, "", rc=-15, timed_out=True)
    sc(f"{m} rc0 metinsiz", m, "", "", rc=0)
    sc(f"{m} hata günlüğü uzun çıktı kırpılır", m, "x" * 20000, "e" * 20000 + "\nson", rc=3)
    sc(f"{m} timeout 2 saat", m, body, "", rc=-9, timed_out=True, timeout_minutes=120)

VEC = []
for i, d in enumerate(S):
    try:
        res = execute(i, d)
    except Exception as e:      # noqa: BLE001
        raise SystemExit(f"{d['name']}: {type(e).__name__}: {e}")
    VEC.append({"name": d["name"], "in": d, "py": res})

# dayanıklılık: aynı senaryo adı tekrar yok
assert len({v["name"] for v in VEC}) == len(VEC), "yinelenen ad"
out = {"now": NOW, "vectors": VEC}
path = os.path.join(env.CRATE, "fixtures", "outcome.json")
text = json.dumps(out, ensure_ascii=False, indent=0) + "\n"
if CHECK:
    cur = open(path, encoding="utf-8").read() if os.path.exists(path) else ""
    if cur != text:
        print("fixtures/outcome.json güncel değil")
        sys.exit(1)
else:
    open(path, "w", encoding="utf-8").write(text)
from collections import Counter  # noqa: E402
print(len(VEC), "vektör", dict(Counter(dict(v["py"]["update_pair"][-1]).get("status") for v in VEC)))
