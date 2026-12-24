#!/usr/bin/env python3
"""C8d dilim 42 (G4): `fixtures/qa_in_golden.json` = Python `web_steward.http_ask` / `_find_question_any` / `http_question_page` / `http_answer`
(sahip kolu + beyin kolu: `brain_may_answer`, `job_request_gate`, RED akışı, `escalate_routine`, ASK kapısı `_brain_ask_answer`: `_claim_ask_gate`,
`_record_brain_denied`, `answer_gate` eklentisi) / `_job_red_seen` / `_job_red_feedback` / `_known_sids` GERÇEK sonuçları: dönüş değeri, ntfy metinleri
(+ `click` HİÇ verilmez), tanı olayları, git çağrıları, direktif/kapı/iş türü çağrıları, durum dosyaları (state/questions/log/projects/jobs/PANIC,
`default` + `aux` kimlikleri) ve proje dosyaları bayt bayt. Ağ ve gerçek git yok (subprocess yamalı), saat ve rastgelelik sabit.

ORACLE = MAIN: sahip kararı (q20261208_162743_d912, `4f4d0ca4`): ntfy bildirimine `/q/<id>?k=` bağlantısı ve `Click` başlığı konmaz. Bu dosya
`ORACLE_PY` ortam değişkeniyle gösterilen `py/` dizinini oracle alır (varsayılan: bu çalışma ağacı). main'in `py/`sini çıkarmak için:
  mkdir -p $SCR/oracle && git archive main py | tar -x -C $SCR/oracle   ->   ORACLE_PY=$SCR/oracle/py
Kullanım: `ORACLE_PY=... PYTHONHASHSEED=0 python3 -I parity/qa_in_golden.py`."""
import copy, json, os, shutil, site, subprocess, sys, tempfile, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
if os.environ.get("ORACLE_PY"):
    env.PY = os.path.abspath(os.environ["ORACLE_PY"])
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
import time as _time  # noqa: E402
from claudeops import review_remote, steward as sw  # noqa: E402
from claudeops import steward_ask  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/qa_in_golden.json")
STEW = sw.STEWARD_DIR
SETTINGS = os.path.join(os.environ["CLAUDEOPS_DIR"], "settings.json")
NOW = [1700000000.0]
T = 1700000000.0
N = [0]


def token_hex(k):
    N[0] += 1
    return f"{N[0]:0{2 * k}x}"


class Clock:
    def __getattr__(self, n):
        return getattr(_time, n)

    def time(self):
        return NOW[0]

    def strftime(self, fmt, t=None):
        return _time.strftime(fmt, _time.gmtime(NOW[0]) if t is None else t)


sw.time = ws.time = steward_ask.time = Clock()
sw.secrets = types.SimpleNamespace(token_hex=token_hex)
os.makedirs(os.path.dirname(SETTINGS), exist_ok=True)
with open(SETTINGS, "w", encoding="utf-8") as f:
    json.dump({"stewards": {"zed": {}}}, f)

NOTES, DIAG, GITLOG, DIRS, GATE_CALLS, KINDS_CALLS, DETAIL, RW, AFTER, ACCESS = [], [], [], [], [], [], [], [], [], []
ST = {"notify_ok": True, "gate": None, "kinds": [], "dir_raise": None, "pb": "https://t.example", "cfg": {}}
HOSTS = {"ph": "node_a"}
ROOT = os.path.realpath(tempfile.mkdtemp(prefix="qa-in-"))
PROJ = ("p1", "p2", "ax", "bp", "jp", "pp")
CWDS = {}
for p in PROJ:
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
ws._name_host = lambda name: HOSTS.get(name, "")
ws.public_base = lambda: ST["pb"]
ws._JOB_RED_SEEN.clear()


def notify(cfg, text, click=""):
    NOTES.append([cfg.sid, text, click])
    return ST["notify_ok"]


def diag(ev, **kw):
    DIAG.append([ev, kw if ev == "job_red_feedback_failed" else str(kw.get("id", ""))])


ws._notify = notify
ws.diag_log = diag


def fake_run(argv, **kw):
    sub = argv[3]
    if sub == "rev-parse":
        return types.SimpleNamespace(stdout="", returncode=0)
    GITLOG.append([sub, argv[2].replace(ROOT, "<R>")] + [a.replace(ROOT, "<R>") for a in argv[4:]])
    return types.SimpleNamespace(stdout="", returncode=0)


ws.subprocess = types.SimpleNamespace(run=fake_run, SubprocessError=subprocess.SubprocessError)
LANG = {"default": "tr", "aux": "en"}


def cfg_of(sid="default"):
    o = ST["cfg"]
    return sw.Config(mode="act", sid=sid, lang=o.get("lang_" + sid, LANG.get(sid, "tr")), brain_name="degnekci", remote_actions=False,
                     ask_gate=o.get("ask_gate", "off"), ask_gate_threshold=o.get("thr", 0.7),
                     ask_gate_owner_projects=o.get("owner_projects", ""))


ws.steward_config = cfg_of


def give_directive(project, text, **kw):
    DIRS.append([project.name, text, kw.get("start_if_stopped"), kw.get("reason"), kw["cfg"].sid, kw.get("actor"), sorted(kw)])
    if ST["dir_raise"]:
        raise RuntimeError(ST["dir_raise"])
    return {"ok": True}


ws._give_directive = give_directive
ws._job_kinds_list = lambda sid: KINDS_CALLS.append(sid) or list(ST["kinds"])
ws._auto_detail = lambda q, paths: DETAIL.append([q.id, paths])
sw.apply_review_where_answer = lambda q, paths=None: RW.append([q.id, q.status, paths])
ws.invalidate_summary = lambda sid=None: AFTER.append("invalidate_summary")
ws.web_ws = types.SimpleNamespace(notify_status_changed=lambda: AFTER.append("notify_status_changed"))


def gate_fn(payload):
    spec = ST["gate"]
    GATE_CALLS.append(copy.deepcopy(payload))
    if spec.get("race"):
        sw.answer_question(spec["race"], "evet owner", "default", by="owner_panel")
    if "raise" in spec:
        raise RuntimeError(spec["raise"].split(": ", 1)[1])
    return spec["reply"]


ws.extensions = types.SimpleNamespace(answer_gate=lambda: gate_fn if ST["gate"] is not None else None)

for name in ("p1", "p2", "bp", "jp"):
    sw.upsert_project(name, phase="planned")
sw.upsert_project("pp", phase="paused")
sw.upsert_project("ax", phase="planned", paths="aux")

FILES = ["state.json", "questions.json", "log.jsonl", "projects.json", "jobs.json", "PANIC", "stewards/aux/state.json",
         "stewards/aux/questions.json", "stewards/aux/log.jsonl", "stewards/aux/projects.json"]
DOCS = [f"{p}/{d}" for p in PROJ for d in ("TODO.md", "TOBEDECIDED.md")]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = None
    return out


LAST = {}


def delta():
    now = snap()
    out = {f: t for f, t in now.items() if LAST.get(f, "<unset>") != t}
    LAST.update(now)
    return out


def docs_snap():
    out = {}
    for d in DOCS:
        p = os.path.join(ROOT, d)
        out[d] = open(p, encoding="utf-8", newline="").read() if os.path.exists(p) else None
    return out


TBD_TEXT = "# TBD\n\n### 7) Dil seçimi\nsoru\n"
for p in ("p1", "ax", "bp", "jp"):
    with open(os.path.join(ROOT, p, "TOBEDECIDED.md"), "w", encoding="utf-8") as f:
        f.write(TBD_TEXT)
    with open(os.path.join(ROOT, p, "TODO.md"), "w", encoding="utf-8") as f:
        f.write("# TODO\n")
SEED = snap()
LAST.update(SEED)
SEED_DOCS = docs_snap()
cases = []


def mkq(id, project="p1", status="open", answer="", answered_by="", **kw):
    if kw.get("source") == "reviewer-where":      # depo motor kaynağını yalnız kendi metniyle tutar
        kw.setdefault("text", f"{id} projesi h" + review_remote.ASK_MARKS[0] + "?")
    return sw.Question(id=id, project=project, text=kw.pop("text", f"TBD#7 {id} hangi dil olsun?"), created_at=kw.pop("created_at", T - 100),
                       status=status, answer=answer, answered_by=answered_by, key=kw.pop("key", "K" + id.upper()), **kw)


def setfiles(files):
    for f, t in (files or {}).items():
        p = os.path.join(STEW, f)
        if t is None:
            if os.path.exists(p):
                os.remove(p)
        else:
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p, "w", encoding="utf-8") as fh:
                fh.write(t)


def run(name, kind, fn, *, now, args=None, qs=None, qs_aux=None, files=None, gate=None, kinds=(), dir_raise=None, notify_ok=True,
        cfg=None, pb="https://t.example", access=None):
    NOW[0] = now
    ST.update(notify_ok=notify_ok, gate=gate, kinds=list(kinds), dir_raise=dir_raise, pb=pb, cfg=cfg or {})
    if qs is not None:
        sw.save_questions(qs)
    if qs_aux is not None:
        sw.save_questions(qs_aux, "aux")
    setfiles(files)
    pre = delta()
    for L in (NOTES, DIAG, GITLOG, DIRS, GATE_CALLS, KINDS_CALLS, DETAIL, RW, AFTER, ACCESS):
        del L[:]
    res = fn()
    cases.append({"name": name, "kind": kind, "now": now, "args": args or {}, "cfg": cfg or {}, "pb": pb, "gate": gate, "kinds": list(kinds),
                  "dir_raise": dir_raise, "notify_ok": notify_ok, "access": access, "pre": pre, "res": res, "notes": list(NOTES),
                  "diag": list(DIAG), "git_log": list(GITLOG), "dirs": list(DIRS), "gate_calls": list(GATE_CALLS),
                  "kinds_calls": list(KINDS_CALLS), "detail": list(DETAIL), "rw": list(RW), "after": list(AFTER),
                  "access_calls": list(ACCESS), "files": delta(), "docs_after": docs_snap()})


tick = [0]


def at():
    tick[0] += 10
    return T + tick[0]


# ---- A) http_ask -----------------------------------------------------------------------------------------------------------
def ask(name, data, sid="default", **kw):
    run(name, "ask", lambda: ws.http_ask(data, sid), now=kw.pop("now", at()), args={"data": data, "sid": sid}, **kw)


ask("ask_brain_no_link", {"project": "p1", "text": "beynin sorusu?", "actor": "brain"}, qs=[])
ask("ask_brain_dup_no_link", {"project": "p1", "text": "beynin sorusu?", "actor": "brain"})
ask("ask_new_basic", {"project": "p1", "text": "hangi dili kullanalım?"}, qs=[])
ask("ask_dup_same_text", {"project": "p1", "text": "hangi dili kullanalım?"})
ask("ask_options_source_detail", {"project": "p2", "text": "hangisi?", "options": ["a", "b", "c"], "source": "cli", "detail": "uzun açıklama"})
ask("ask_empty_text", {"project": "p1", "text": "   "})
ask("ask_missing_text", {"project": "p1"})
ask("ask_no_project", {"text": "projesiz soru?"})
ask("ask_remote_prefix", {"project": "ph", "text": "uzak proje sorusu?"})
ask("ask_notify_fails_not_marked", {"project": "p1", "text": "bildirim gitmedi sorusu?"}, notify_ok=False)
ask("ask_no_public_base", {"project": "p1", "text": "tünelsiz soru?"}, pb="")
ask("ask_numeric_text", {"project": "p2", "text": 12345})
ask("ask_options_not_list", {"project": "bp", "text": "seçenekler dizge?", "options": "abc"})
ask("ask_options_many_long", {"project": "jp", "text": "çok seçenek?", "options": ["x" * 100, "", "b", "c", "d", "e", "f", "g"]})
ask("ask_falsy_fields", {"project": 0, "text": "falsy proje alanı?", "source": "", "detail": None})
ask("ask_aux_sid", {"project": "ax", "text": "aux kimliği sorusu?"}, sid="aux", qs_aux=[])
ask("ask_over_open_limit_merges", {"project": "p1", "text": "altıncı farklı soru metni burada"})
ask("ask_reasked_answered_duplicate", {"project": "p2", "text": "kalıcı soru metni burada yazılı"},
    qs=[mkq("rq1", "p2", status="answered", answer="evet", answered_by="owner_panel", text="kalıcı soru metni burada yazılı", answered_at=T - 10)])
ask("ask_aux_empty", {"project": "ax", "text": ""}, sid="aux")
ask("ask_long_text_capped", {"project": "pp", "text": "u" * 5000})
ask("ask_secret_masked", {"project": "ax", "text": "parola=abc123 ile giriş yapayım mı?"})
WAKE = lambda: [mkq("wk1", "p2", text="`plan.md` ve `run.py` için hangi yöntem olsun?", options=["A", "B"], detail="eski", notified_at=T - 50, deferred_until=T + 10 ** 6)]
ask("ask_wakes_deferred", {"project": "p2", "text": "`run.py` bitti; `plan.md` ACİL, yarın son gün: gönderilsin mi?", "options": ["Gönder", "Bekle"]}, qs=WAKE())
ask("ask_deferred_small_rewording_stays_quiet", {"project": "p2", "text": "Şimdi `plan.md` ve `run.py` için hangi yöntem olsun?"}, qs=WAKE())
ask("ask_engine_source_stands_alone", {"project": "p2", "text": "`plan.md` ve `run.py` için fable high kullanılsın mı?", "source": "upper_model"}, qs=WAKE())

# ---- B) http_question_page -------------------------------------------------------------------------------------------------
KN = ["default", "zed", "aux"]


def page(name, qid, key="", token_ok=False, form=None, sid="", access=None, **kw):
    acc = None
    if access == "true":
        acc = lambda p, s: ACCESS.append([p, s]) or True
    elif access == "false":
        acc = lambda p, s: ACCESS.append([p, s]) or False
    elif access == "raise":
        def acc(p, s):
            ACCESS.append([p, s])
            raise RuntimeError("boom")
    run(name, "page", lambda: list(ws.http_question_page(qid, key, token_ok, form, sid, acc)), now=kw.pop("now", at()),
        args={"qid": qid, "key": key, "token_ok": token_ok, "form": form, "sid": sid}, access=access, **kw)


Q1 = lambda: [mkq("pg1"), mkq("pg2", status="answered", answer="tamam", answered_by="owner_panel"), mkq("pg3", key=""),
              mkq("pg4", options=["evet", "hayır"]), mkq("pg5", source="reviewer-where", project="p2")]
page("page_unknown_id", "nope", "x", qs=Q1(), qs_aux=[mkq("pa1", "ax", key="KAAA")])
page("page_empty_qid", "", "x")
page("page_invalid_sid", "pg1", "KPG1", sid="Bad Sid!")
page("page_unknown_valid_sid", "pg1", "KPG1", sid="qqq")
page("page_known_sid_without_store_key_fallback", "pg1", "KPG1", sid="zed")
page("page_known_sid_without_store_no_key_404", "pg1", token_ok=True, sid="zed")
page("page_denied_no_key", "pg1")
page("page_denied_wrong_key", "pg1", "WRONG")
page("page_denied_key_prefix", "pg1", "KPG")
page("page_key_ok_get", "pg1", "KPG1")
page("page_token_get_with_key_question", "pg1", token_ok=True)
page("page_token_get_keyless_record", "pg3", token_ok=True)
page("page_keyless_record_key_given_denied", "pg3", "KPG3")
page("page_already_answered", "pg2", "KPG2")
page("page_options_render", "pg4", "KPG4")
page("page_post_empty_400", "pg1", "KPG1", form={"answer": ""})
page("page_post_blank_400", "pg1", "KPG1", form={"answer": "   "})
page("page_post_no_answer_field_400", "pg1", "KPG1", form={})
page("page_post_done", "pg1", "KPG1", form={"answer": "evet bu işi yap ve rapor ver"})
page("page_post_again_shows_already", "pg1", "KPG1", form={"answer": "ikinci"})
page("page_post_option_number", "pg4", "KPG4", form={"answer": "2"})
page("page_post_defer_keeps_open", "pg3", token_ok=True, form={"answer": "bekle"})
page("page_post_too_long", "pg3", token_ok=True, form={"answer": "x" * 20001})
page("page_post_review_where", "pg5", "KPG5", form={"answer": "local"})
page("page_aux_by_sid", "pa1", "KAAA", sid="aux", qs=Q1(), qs_aux=[mkq("pa1", "ax", key="KAAA")])
page("page_aux_post_done", "pa1", "KAAA", sid="aux", form={"answer": "tamam yap şu işi"})
page("page_aux_scan_without_sid", "pa2", "KAB", qs_aux=[mkq("pa2", "ax", key="KAB")])
page("page_aux_scan_get_keyless_denied", "pa2", "", token_ok=False)
page("page_sid_mismatch_key_fallback", "pg4", "KPG4", sid="aux")
page("page_sid_mismatch_no_key_404", "pg4", token_ok=True, sid="aux")
page("page_sid_mismatch_wrong_key_404", "pg4", "KPA1", sid="aux")
page("page_dup_id_key_picks_aux", "dd1", "KAUX", qs=[mkq("dd1", key="KDEF")], qs_aux=[mkq("dd1", "ax", key="KAUX")])
page("page_dup_id_key_picks_default", "dd1", "KDEF")
page("page_dup_id_no_match_first_hit_token", "dd1", "NOPE", token_ok=True)
page("page_dup_id_no_match_denied", "dd1", "NOPE")
page("page_access_true", "dd1", "NOPE", access="true")
page("page_access_false", "dd1", "NOPE", access="false")
page("page_access_raises_false", "dd1", "NOPE", access="raise")
page("page_access_not_called_with_token", "dd1", "NOPE", token_ok=True, access="false")
page("page_access_not_needed_key_ok", "dd1", "KDEF", access="false")
page("page_access_called_even_if_key_ok_token_false", "dd1", "KDEF", access="true")
page("page_post_aux_known_sid_empty_400", "dd1", "KAUX", sid="aux", form={"answer": ""})
page("page_lang_en_aux_missing", "none", "k", sid="aux")
page("page_post_extra_texts_split", "ex1", "KEX1", form={"answer": "a"},
     qs=[mkq("ex1", extra_texts=["ikinci soru metni", "üçüncü"], options=["x", "y"])], qs_aux=[])
page("page_xss_text_escaped", "xs1", "KXS1", qs=[mkq("xs1", text="<b>\"'&</b> soru", options=["<i>", "'q'"], detail="d<>")])

# ---- C) http_answer: sahip kolu --------------------------------------------------------------------------------------------
QA = lambda: [mkq("oa1"), mkq("oa2", options=["evet", "hayır"]), mkq("oa3", project=""), mkq("oa4", status="answered", answer="eski", answered_by="owner_cli"),
              mkq("oa5", source="reviewer-where", project="p2"), mkq("oa6", extra_texts=["ek soru"], options=["x", "y"]),
              mkq("oa7", project="p2"), mkq("oa8", project="nonreg"), mkq("oa9", text="TBD#7 kısa?")]


def ans(name, data, sid="default", **kw):
    run(name, "answer", lambda: ws.http_answer(data, sid), now=kw.pop("now", at()), args={"data": data, "sid": sid}, **kw)


ans("ans_owner_panel_default_by", {"id": "oa1", "answer": "evet bu işi yap ve sonra rapor ver"}, qs=QA(), qs_aux=[mkq("oa1", "ax")])
ans("ans_by_owner_cli", {"id": "oa2", "answer": "2", "by": "owner_cli"})
ans("ans_by_cops_prefix", {"id": "oa7", "answer": "tamam şunu uygula lütfen", "by": "cops"})
ans("ans_by_phone", {"id": "oa8", "answer": "olur", "by": "owner_phone"})
ans("ans_by_unknown_is_panel", {"id": "oa9", "answer": "kısa", "by": "hacker"}, qs=QA())
ans("ans_by_motor_is_panel", {"id": "oa3", "answer": "motor cevabı", "by": "motor"})
ans("ans_by_not_string", {"id": "oa1", "answer": "yeniden", "by": 5})
ans("ans_empty_answer", {"id": "oa1", "answer": "  "})
ans("ans_missing_answer", {"id": "oa1"})
ans("ans_too_long", {"id": "oa1", "answer": "x" * 20001})
ans("ans_button_splits_extra", {"id": "ob1", "answer": "evet"}, qs=[mkq("ob1", extra_texts=["ek soru", "ikinci ek"], options=["evet", "hayır"])])
ans("ans_long_answer_kept", {"id": "ob2", "answer": "kural " * 500 + "SON KURAL"}, qs=[mkq("ob2")])
ans("ans_stored_wrong_engine_source", {"id": "ob3", "answer": "evet, (a) 7 gün olsun lütfen"},
    qs=[mkq("ob3", source=sw.OWNED_ADOPT_SOURCE), mkq("ob4", "p2", source="reviewer-where", text="oturum sorusu mu?")])
ans("ans_stored_wrong_reviewer_source", {"id": "ob4", "answer": "hayır, bunu böyle yapma lütfen"})
ans("ans_reset", {"id": "oa1", "answer": "x"}, qs=QA())
ans("ans_unknown_id", {"id": "zzz", "answer": "x"})
ans("ans_missing_id", {"answer": "x"})
ans("ans_numeric_id", {"id": 12, "answer": 34})
ans("ans_overwrite_answered", {"id": "oa4", "answer": "yeni cevap bu"})
ans("ans_defer_word", {"id": "oa6", "answer": "sonra"}, qs=QA())
ans("ans_bare_choice_splits_extra", {"id": "oa6", "answer": "a"})
ans("ans_review_where_port", {"id": "oa5", "answer": "node_b /srv/x"})
ans("ans_aux_sid", {"id": "oa1", "answer": "tamam şunu yapalım lütfen"}, sid="aux", qs_aux=[mkq("oa1", "ax")])
ans("ans_persist_only_passthrough", {"persist_only": True, "id": "oa4"}, qs=QA())
ans("ans_persist_only_unknown", {"persist_only": True, "id": "none"})
ans("ans_actor_not_brain_ignored", {"id": "oa9", "answer": "tamam yap", "actor": "human"}, qs=QA())

# ---- D) http_answer: beyin kolu (rutin) ------------------------------------------------------------------------------------
BR = lambda: [mkq("br1", "bp", routine=True, text="rutin: devam edeyim mi?"),
              mkq("br2", "bp", routine=True, text="rutin: force-push yapayım mı?"),
              mkq("br3", "bp", text="STEWARD-ASK sorusu?"),
              mkq("br4", "bp", routine=True, text="rutin kısa"),
              mkq("br5", "bp", routine=True, text="rutin: parolayı sileyim mi?", source="x"),
              mkq("br6", "bp", status="answered", answer="eski", answered_by="owner_panel", routine=True),
              mkq("br7", "bp", status="answered", answer="gerek yok", answered_by="owner_panel", routine=True, text=sw.JOB_REQUEST_PREFIX + "embed a.txt")]
B = lambda **d: {"actor": "brain", **d}
ans("br_routine_ok_action_persisted", B(id="br1", answer="devam et ve bu işi şu şekilde tamamla lütfen"), qs=BR())
ans("br_routine_ok_short_not_persisted", B(id="br4", answer="evet"))
ans("br_owner_only_routine_escalated", B(id="br2", answer="evet yap"))
ans("br_owner_only_routine_second_denied_again", B(id="br5", answer="evet sil"))
ans("br_non_routine_gate_off_denied", B(id="br3", answer="tamam"))
ans("br_unknown_id_falls_to_answer", B(id="nope", answer="x"))
ans("br_already_answered_job_red_no_question", B(id="br7", answer="RED: tür yok, bu iş için kayıtlı bir tür bulunamadı"))
ans("br_already_answered_routine_refused", B(id="br6", answer="yeniden bu şekilde yap lütfen"))
ans("br_empty_answer_error", B(id="br4", answer=""), qs=BR())
ans("br_denied_state_prunes_old", B(id="br3", answer="x"), now=T + 20 * 86400,
    files={"state.json": json.dumps({"brain_denied": {"old": T, "new": T + 19 * 86400, "bad": "x", "flag": True}, "other": 1})})

# ---- E) iş isteği kapısı + RED akışı ---------------------------------------------------------------------------------------
JP = sw.JOB_REQUEST_PREFIX
JQ = lambda: [mkq("jb1", "jp", routine=True, text=JP + "embed a.txt"), mkq("jb2", "jp", routine=True, text=JP + "embed b.txt"),
              mkq("jb3", "jp", routine=True, text=JP + "import_registry c.txt"), mkq("jb4", "jp", routine=True, text=JP + "embed d.txt"),
              mkq("jb5", "jx", routine=True, text=JP + "embed e.txt"), mkq("jb6", "jp", routine=True, text=JP + "embed f.txt"),
              mkq("jb7", "jp", routine=True, text=JP + "embed g.txt", created_at=T + 5000),
              mkq("jb8", "jp", routine=True, text=JP + "x" * 600)]
RED = "RED: tür yok, bu iş için kayıtlı bir tür bulunamadı"
ans("job_not_submitted_bare_devam", B(id="jb1", answer="devam"), qs=JQ(), files={"jobs.json": "[]"})
ans("job_red_first_new_question_and_directive", B(id="jb1", answer=RED), kinds=["embed", "import_registry"], files={"jobs.json": None})
ans("job_red_repeat_same_reason_no_new_question", B(id="jb2", answer=RED + " 123"), kinds=["embed"], qs=JQ())
ans("job_red_repeat_empty_kinds", B(id="jb3", answer="red - " + "tür yok, bu iş için kayıtlı bir tür bulunamadı!!"), qs=JQ())
ans("job_red_different_reason_asks_again", B(id="jb4", answer="RED: dosya belirsiz, hangi dosya olduğu anlaşılamadı"), qs=JQ())
ans("job_red_after_24h_asks_again", B(id="jb6", answer=RED), now=T + 4000 + 90000, qs=JQ(), kinds=["x"])
ans("job_red_unregistered_project_no_directive", B(id="jb5", answer=RED), qs=JQ())
ans("job_red_directive_raises_diag", B(id="jb1", answer="RED: tamamen başka gerekçe burada yazılı"), qs=JQ(), dir_raise="boom", kinds=["k"])
ans("job_red_short_reason_blocked", B(id="jb2", answer="RED: kısa"), qs=JQ())
ans("job_submitted_after_request_allows", B(id="jb7", answer="gönderildi: job-1 bu işi böyle yaptım"), qs=JQ(),
    files={"jobs.json": json.dumps([{"project": "jp", "created_at": T + 5100, "id": "j1"}, "x", 5])})
ans("job_submitted_before_request_not_allowed", B(id="jb4", answer="devam"), qs=JQ(),
    files={"jobs.json": json.dumps([{"project": "jp", "created_at": T - 9999}])})
ans("job_other_project_job_not_allowed", B(id="jb4", answer="devam"), files={"jobs.json": json.dumps([{"project": "bp", "created_at": T + 9000}])})
ans("job_red_long_text_capped", B(id="jb8", answer="RED: " + "gerekçe " * 40), qs=JQ(), files={"jobs.json": None})

# ---- F) ASK kapısı (`_brain_ask_answer`) -----------------------------------------------------------------------------------
GQ = lambda: [mkq(f"ag{i}", "bp", text=f"STEWARD-ASK {i}: hangi yolu seçelim?") for i in range(1, 25)] + \
              [mkq("agc", "bp", status="answered", answer="eski", answered_by="owner_panel"), mkq("agn", "", text="projesiz sorusu"),
               mkq("agp", "pp"), mkq("ags", "bp", source="reviewer-where"), mkq("agk", "bp", text="parola gerekiyor mu?"),
               mkq("agj", "bp", text=JP + "embed z.txt"), mkq("agx", "bp", extra_texts=["ek"], text="birleşik soru"),
               mkq("agd", "bp", deferred_until=T + 10 ** 9), mkq("agw", "bp", text="telefonda dene?")]
OK = {"allow": True, "agree": True, "confidence": 0.9, "risk": "routine", "predicted": "evet derim"}
ON, SH = {"ask_gate": "on"}, {"ask_gate": "shadow"}
A = lambda i, ans_="evet, bu yolu seçelim ve işi bitirelim": B(id=i, answer=ans_)
ans("ag_off_falls_to_brain_may_answer", A("ag1"), qs=GQ(), cfg={"ask_gate": "off"})
ans("ag_closed_already_answered", A("agc"), cfg=ON, gate={"reply": OK})
ans("ag_blocked_no_project", A("agn"), cfg=ON, gate={"reply": OK})
ans("ag_blocked_paused", A("agp"), cfg=ON, gate={"reply": OK})
ans("ag_blocked_owner_source", A("ags"), cfg=ON, gate={"reply": OK})
ans("ag_blocked_credentials", A("agk"), cfg=ON, gate={"reply": OK})
ans("ag_blocked_job_request", A("agj"), cfg=ON, gate={"reply": OK})
ans("ag_blocked_combined", A("agx"), cfg=ON, gate={"reply": OK})
ans("ag_blocked_deferred", A("agd"), cfg=ON, gate={"reply": OK})
ans("ag_blocked_owner_hands", A("agw"), cfg=ON, gate={"reply": OK})
ans("ag_blocked_owner_project_cfg", A("ag2"), cfg={"ask_gate": "on", "owner_projects": "pp, bp"}, gate={"reply": OK})
ans("ag_empty_answer", A("ag1", "   "), cfg=ON, gate={"reply": OK})
ans("ag_defer_answer", A("ag1", "sonra"), cfg=ON, gate={"reply": OK})
ans("ag_shadow_logs_only", A("ag3"), cfg=SH, gate={"reply": OK})
ans("ag_shadow_second_call_silent", A("ag3"), cfg=SH, gate={"reply": OK})
ans("ag_on_allow_answers_with_prefix", A("ag4", "evet bu yolu seç ve sonra rapor ver lütfen"), cfg=ON, gate={"reply": OK})
ans("ag_on_second_call_refused", A("ag3"), cfg=ON, gate={"reply": OK})
ans("ag_on_conf_below_threshold_denied", A("ag5"), cfg=ON, gate={"reply": {**OK, "confidence": 0.5}})
ans("ag_on_conf_equal_threshold_allows", A("ag6"), cfg=ON, gate={"reply": {**OK, "confidence": 0.7}})
ans("ag_on_conf_int_allows", A("ag7"), cfg=ON, gate={"reply": {**OK, "confidence": 1}})
ans("ag_on_conf_bool_denied", A("ag8"), cfg=ON, gate={"reply": {**OK, "confidence": True}})
ans("ag_on_conf_string_denied", A("ag9"), cfg=ON, gate={"reply": {**OK, "confidence": "0.95"}})
ans("ag_on_agree_false_denied", A("ag10"), cfg=ON, gate={"reply": {**OK, "agree": False}})
ans("ag_on_agree_null_denied", A("ag11"), cfg=ON, gate={"reply": {**OK, "agree": None}})
ans("ag_on_allow_missing_denied", A("ag12"), cfg=ON, gate={"reply": {k: v for k, v in OK.items() if k != "allow"}})
ans("ag_on_risk_not_routine_denied", A("ag13"), cfg=ON, gate={"reply": {**OK, "risk": "high"}})
ans("ag_on_threshold_cfg_strict", A("ag14"), cfg={"ask_gate": "on", "thr": 0.95}, gate={"reply": OK})
ans("ag_on_no_gate_denied_no_gate_error", A("ag15"), cfg=ON, gate=None)
ans("ag_on_gate_raises", A("ag16"), cfg=ON, gate={"raise": "RuntimeError: boom"})
ans("ag_on_gate_raises_long_message", A("ag17"), cfg=ON, gate={"raise": "RuntimeError: " + "m" * 300})
ans("ag_on_gate_returns_list", A("ag18"), cfg=ON, gate={"reply": [1, 2]})
ans("ag_on_gate_returns_none", A("ag19"), cfg=ON, gate={"reply": None})
ans("ag_on_predicted_long_and_numeric", A("ag20"), cfg=ON, gate={"reply": {**OK, "predicted": "p" * 300, "confidence": 0.1}})
ans("ag_on_predicted_number", A("ag21"), cfg=ON, gate={"reply": {**OK, "predicted": 123, "confidence": None}})
ans("ag_on_race_owner_answers_during_allow", A("ag22"), cfg=ON, gate={"reply": OK, "race": "ag22"})
ans("ag_on_race_owner_answers_during_deny", A("ag23"), cfg=ON, gate={"reply": {**OK, "allow": False}, "race": "ag23"})
ans("ag_panic_forces_shadow", A("ag24"), cfg=ON, gate={"reply": OK}, files={"PANIC": "1 test"})
ans("ag_panic_shadow_then_clear", A("ag24"), cfg=ON, gate={"reply": OK}, files={"PANIC": None})
ans("ag_long_answer_and_text_capped", B(id="ag2", answer="z" * 400), qs=[mkq("ag2", "bp", text="s" * 400)], cfg=SH, gate={"reply": OK})
ans("ag_on_allow_not_action_not_persisted", A("ag25", "evet"), qs=[mkq("ag25", "bp", text="STEWARD-ASK kısa?")], cfg=ON, gate={"reply": OK})
ans("ag_on_answer_stripped_in_payload", A("ag26", "  evet bu yolu seç ve devam et  "), qs=[mkq("ag26", "bp", text="STEWARD-ASK strip?")], cfg=ON, gate={"reply": OK})
ans("ag_routine_ignores_ask_gate_on", B(id="br1x", answer="devam et bu işi tamamla lütfen"), qs=[mkq("br1x", "bp", routine=True, text="rutin x?")], cfg=ON, gate={"reply": OK})
ans("ag_on_aux_sid_deny_notify_prefix", A("agx1"), sid="aux", qs_aux=[mkq("agx1", "ax", text="STEWARD-ASK aux?")], cfg=ON,
    gate={"reply": {**OK, "agree": False}})

# ---- G) kimlik listesi -----------------------------------------------------------------------------------------------------
run("known_sids", "known_sids", lambda: ws._known_sids(), now=at())

shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seed": SEED, "seed_docs": SEED_DOCS, "settings": {"stewards": {"zed": {}}}, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases))
for c in cases:
    r = json.dumps(c["res"], ensure_ascii=False)
    print(c["name"], r[:150], "notes", len(c["notes"]))
