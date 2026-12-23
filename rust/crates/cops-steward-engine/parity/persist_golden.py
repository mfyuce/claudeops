#!/usr/bin/env python3
"""C8d dilim 41 (G3): `fixtures/persist_golden.json` = Python `web_steward._persist_if_due` / `_persist_owner_answer` (yerel + uzak kol,
git add/commit, `persist_retry` kuyruğu, bildirim) / `_persist_retry_step_inner` / `http_answer(persist_only)` GERÇEK sonuçları:
dönüş değeri, ntfy metinleri, diag olayları, git çağrı günlüğü, uzak okuma/yazma günlüğü, durum dosyaları (state/questions/log/projects)
ve proje dosyaları (TODO.md/TOBEDECIDED.md). Rust `tests/persist_parity.rs` aynı sırayla koşar; dosyalar BİREBİR eşit olmalı. Ağ ve
gerçek git yok (subprocess yamalı), saat ve rastgelelik sabit.
Kullanım: `PYTHONHASHSEED=0 python3 -I parity/persist_golden.py`."""
import json, os, shutil, site, subprocess, sys, tempfile, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
import time as _time  # noqa: E402
from claudeops import hosts as hosts_mod  # noqa: E402
from claudeops import review_remote  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/persist_golden.json")
STEW = sw.STEWARD_DIR
NOW = [1700000000.0]
T = 1700000000.0


class Clock:
    def __getattr__(self, n):
        return getattr(_time, n)

    def time(self):
        return NOW[0]

    def strftime(self, fmt, t=None):
        return _time.strftime(fmt, _time.gmtime(NOW[0]) if t is None else t)


sw.time = ws.time = Clock()
NOTES = []
DIAG = []
ws._notify = lambda cfg, text, click="": NOTES.append(text) or True
ws.diag_log = lambda ev, **kw: DIAG.append([ev, str(kw.get("id", ""))])
ROOT = os.path.realpath(tempfile.mkdtemp(prefix="persist-"))
CWDS = {}
for p in ("p1", "p2", "p4"):
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))

# ---- git: gerçek süreç YOK -------------------------------------------------------------------------------------------
GIT = {"add": "ok", "commit": "ok"}
GITLOG = []


def norm(s):
    return s.replace(ROOT, "<R>") if isinstance(s, str) else s


def fake_run(argv, **kw):
    sub = argv[3]
    if sub == "rev-parse":
        return types.SimpleNamespace(stdout="", returncode=0)
    GITLOG.append([sub, norm(argv[2])] + [norm(a) for a in argv[4:]])
    mode = GIT[sub]
    if mode == "raise":
        raise subprocess.TimeoutExpired(argv, 20)
    return types.SimpleNamespace(stdout="", returncode=1 if mode == "rc1" else 0)


ws.subprocess = types.SimpleNamespace(run=fake_run, SubprocessError=subprocess.SubprocessError)

# ---- uzak host ------------------------------------------------------------------------------------------------------
KNOWN = {"ulak_31", "yuhem", "ghost"}
hosts_mod.get_host = lambda h: {"name": h} if h in KNOWN else None
ws.hosts_mod.get_host = hosts_mod.get_host
ST = {"status": None}
GET_LOG = []
POST_LOG = []
POSTS = [{"ok": True}]
PGETS = {}
ws._backing_off = lambda host, now: False


def pget(path, host, params, timeout=None):
    GET_LOG.append([host, path, dict(params), timeout])
    q = PGETS.get(params.get("path", ""), [])
    if len(q) > 1:
        return q.pop(0)
    return q[0] if q else ({}, 0)


def ppost(path, host, body, timeout=None):
    POST_LOG.append([host, path, dict(body)])
    r = POSTS.pop(0) if len(POSTS) > 1 else POSTS[0]
    return (r, 200)


ws._remote = types.SimpleNamespace(status=lambda h: ST["status"], get=pget, post=ppost)
CFG = {"remote_actions": True, "lang": "tr"}
ws.steward_config = lambda sid="default": sw.Config(mode="act", sid=sid, lang=CFG["lang"], brain_name="degnekci",
                                                    remote_actions=CFG["remote_actions"])
KNOWN.add("ghost")
for name, host in (("p1", ""), ("p2", ""), ("p4", ""), ("p5", ""), ("p3", "ulak_31"), ("p6", "ghost")):
    sw.upsert_project(name, phase="planned", **({"host": host} if host else {}))
sw.upsert_project("p3b", phase="planned", host="ulak_31", paths="aux")
KNOWN.discard("ghost")
AUX = sw.paths_for("aux").projects
SEED_EXTRA = {os.path.relpath(AUX, STEW): open(AUX, encoding="utf-8").read()}

FILES = ["state.json", "questions.json", "log.jsonl", "projects.json"]
DOCS = ["p1/TODO.md", "p1/TOBEDECIDED.md", "p2/TODO.md", "p2/TOBEDECIDED.md", "p4/TODO.md", "p4/TOBEDECIDED.md"]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = ""
    return out


LAST = {}


def delta():
    now = snap()
    out = {f: t for f, t in now.items() if LAST.get(f) != t}
    LAST.update(now)
    return out


def docs_snap():
    out = {}
    for d in DOCS:
        p = os.path.join(ROOT, d)
        if os.path.isdir(p):
            out[d] = {"dir": True}
        elif os.path.exists(p):
            out[d] = open(p, encoding="utf-8", newline="").read()
        else:
            out[d] = None
    return out


def apply_docs(ops):
    for d, v in ops.items():
        p = os.path.join(ROOT, d)
        if os.path.isdir(p):
            shutil.rmtree(p)
        elif os.path.exists(p):
            os.remove(p)
        if v is None:
            continue
        if isinstance(v, dict):
            os.makedirs(p)
        else:
            with open(p, "w", encoding="utf-8", newline="") as f:
                f.write(v)


def mkq(id, project, answered_by="owner_panel", answer="tamam bu işi şimdi yap ve sonra rapor ver", text="TBD#7 hangi dil olsun?",
        status="answered", source=""):
    return sw.Question(id=id, project=project, text=text, created_at=T - 100, status=status, answer=answer if status != "open" else "",
                       answered_by=answered_by if status != "open" else "", source=source)


def set_queue(q):
    st = sw.load_state()
    st["persist_retry"] = q
    sw.save_state(st)


def row(name, cwd="/srv/p3", running=True):
    return {"name": name, "running": running, "cwd": cwd, "tmux": True, "cli": "claude"}


G = lambda text: ({"ok": True, "text": text}, 200)
NF = ({"ok": False, "code": "files_not_found"}, 404)
TBD3 = "/srv/p3/TOBEDECIDED.md"
TODO3 = "/srv/p3/TODO.md"
TBD_TEXT = "# TBD\n\n### 7) Dil seçimi\nsoru\n\n### 8) Başka\nx\n"
cases = []
DOC_SEED = {"p1/TOBEDECIDED.md": TBD_TEXT, "p1/TODO.md": "# TODO\n- [ ] eski\n",
            "p4/TOBEDECIDED.md": "# T\r\n\r\n### 7) a\r\nb\r\n"}
apply_docs(DOC_SEED)
SEED = snap()
LAST.update(SEED)
SEED_DOCS = docs_snap()


def run(name, fn, *, now=T, lang="tr", actions=True, qs=None, queue=None, docs=None, git=None, status="fresh", sessions=None,
        gets=None, posts=None, index_remote=False):
    """`fn()` = Python çağrısı; `qs`: bu durumda sw'e yazılacak sorular; `queue`: `state.persist_retry` (None = dokunma)."""
    NOW[0] = now
    CFG["lang"] = lang
    CFG["remote_actions"] = actions
    if qs is not None:
        sw.save_questions(qs)
    if queue is not None:
        set_queue(queue)
    if docs:
        apply_docs(docs)
    GIT.update({"add": "ok", "commit": "ok"})
    GIT.update(git or {})
    sessions = [row("p320261214")] if sessions is None else sessions
    ST["status"] = ({"ok": True, "last_ok_at": now if status == "fresh" else now - 600, "sessions": sessions, "closed": []}
                    if status != "none" else None)
    PGETS.clear()
    PGETS.update({k: [tuple(x) for x in v] for k, v in (gets or {}).items()})
    POSTS[:] = list(posts or [{"ok": True}])
    pre = delta()
    del NOTES[:]; del DIAG[:]; del GITLOG[:]; del GET_LOG[:]; del POST_LOG[:]
    res = fn()
    cases.append({"name": name, "now": now, "lang": lang, "actions": actions, "status": status, "sessions": sessions,
                  "qs": None if qs is None else [json.loads(json.dumps(__import__("dataclasses").asdict(q))) for q in qs],
                  "pre": pre, "docs": docs or {}, "git": git or {}, "gets": {k: [list(x) for x in v] for k, v in (gets or {}).items()},
                  "posts": posts or [{"ok": True}], "res": res, "notes": list(NOTES), "diag": list(DIAG), "git_log": list(GITLOG),
                  "gets_log": [list(x) for x in GET_LOG], "posts_log": [list(x) for x in POST_LOG], "files": delta(),
                  "docs_after": docs_snap()})



def gate(name, q, **kw):
    run(name, lambda: ws._persist_if_due(q, "default"), qs=kw.pop("qs", [q]), **kw)
    cases[-1]["kind"] = "gate"
    cases[-1]["qid"] = q.id


LONG = "tamam bu işi şimdi yap ve sonra rapor ver"
# ---- A) kapı (`_persist_if_due`) -----------------------------------------------------------------------------------------
gate("gate_open", mkq("qa1", "p1", status="open"))
gate("gate_no_project", mkq("qa2", ""))
gate("gate_reviewer_where", mkq("qa3", "p1", source="reviewer-where", text=review_remote.ask_text("p1", "yuhem")))
gate("gate_answerer_empty", mkq("qa4", "p1", answered_by=""))
gate("gate_answerer_unknown", mkq("qa5", "p1", answered_by="danis"))
gate("gate_brain_short", mkq("qa6", "p1", answered_by="brain", answer="evet"))
gate("gate_brain_nudge", mkq("qa7", "p1", answered_by="brain", answer="devam et ve işi bitir sonra rapor yaz lütfen"))
# ---- B) yerel kol --------------------------------------------------------------------------------------------------------
gate("local_written_both", mkq("qb1", "p1"), now=T + 10)
gate("local_already_again", mkq("qb1", "p1"), now=T + 20)
gate("local_already_log_deduped", mkq("qb1", "p1"), now=T + 30)
gate("local_short_unlinked", mkq("qb2", "p1", answer="evet", text="TBD#99 sorusu"), now=T + 40)
gate("local_new_files_created", mkq("qb3", "p2", text="yeni dosya"), now=T + 50)
gate("local_git_add_fails_no_commit", mkq("qb4", "p1", answer="hayır", text="TBD#8 başka"), now=T + 60, git={"add": "rc1"})
gate("local_git_add_raises", mkq("qb5", "p1", answer="olur", text="TBD#8 başka?"), now=T + 70, git={"add": "raise"})
gate("local_git_commit_raises", mkq("qb6", "p1", answer="peki", text="TBD#7 yine"), now=T + 80, git={"commit": "raise"})
gate("local_owner_cli", mkq("qb7", "p1", answered_by="owner_cli", answer="kabul"), now=T + 90)
gate("local_cops", mkq("qb8", "p1", answered_by="cops", answer="(sahip adına cops) tamam"), now=T + 100)
gate("local_owner_phone", mkq("qb9", "p1", answered_by="owner_phone", answer="olsun"), now=T + 110)
gate("local_brain_action", mkq("qb10", "p1", answered_by="brain", answer="bu işi şimdi şu şekilde yap lütfen derhal"), now=T + 120)
gate("local_crlf_normalized", mkq("qb11", "p4", answer="tamam"), now=T + 130)
gate("local_no_folder_tr_notify", mkq("qb12", "p5"), now=T + 140)
gate("local_no_folder_en_notify", mkq("qb13", "p5", answer="short"), now=T + 150, lang="en")
gate("local_no_folder_brain_silent", mkq("qb14", "p5", answered_by="brain"), now=T + 160)
gate("local_tbd_is_dir_error", mkq("qb15", "p2", answer="kısa"), now=T + 170, docs={"p2/TOBEDECIDED.md": {}})
gate("local_todo_is_dir_after_tbd", mkq("qb16", "p1"), now=T + 180, docs={"p1/TODO.md": {}})
gate("local_restore_todo", mkq("qb17", "p1", answer="ok"), now=T + 185, docs={"p1/TODO.md": "# TODO\n", "p2/TOBEDECIDED.md": None})
# P3-07: sahip cevabını değiştirdi
gate("changed_first", mkq("qb20", "p1"), now=T + 190)
gate("changed_answer_updates_both", mkq("qb20", "p1", answer="vazgeçtim, bunun yerine ötekini yap lütfen"), now=T + 191)
gate("changed_same_again", mkq("qb20", "p1", answer="vazgeçtim, bunun yerine ötekini yap lütfen"), now=T + 192)
gate("changed_to_short_updates_todo", mkq("qb20", "p1", answer="B"), now=T + 193)
gate("changed_short_opens_no_todo", mkq("qb21", "p1", answer="A"), now=T + 194)
gate("changed_short_same_skips_todo", mkq("qb21", "p1", answer="A"), now=T + 194.5)
gate("changed_short_again_no_todo", mkq("qb21", "p1", answer="B"), now=T + 195)
# P3-08: yerel yazım hatası kuyruğa girer, öteki belge yine yazılır
gate("local_todo_is_dir_queued", mkq("qb22", "p1"), now=T + 196, docs={"p1/TODO.md": {}})
gate("local_restore_todo_again", mkq("qb23", "p1", answer="ok"), now=T + 197, docs={"p1/TODO.md": "# TODO\n"})
# ---- C) uzak kol ---------------------------------------------------------------------------------------------------------
Q = lambda i, **k: mkq(i, "p3", **k)
gate("remote_written_tbd_short", Q("qc1", answer="evet"), now=T + 200, gets={TBD3: [G("# TBD\n"), G("# TBD\n")]})
gate("remote_written_both", Q("qc2"), now=T + 210,
     gets={TBD3: [G("# TBD\n"), G("# TBD\n")], TODO3: [G("# TODO\n"), G("# TODO\n")]})
gate("remote_already", Q("qc3", answer="evet"), now=T + 220, gets={TBD3: [G("# TBD\n- Sahip cevabı (x) [qc3]: evet\n")]})
gate("remote_mention_is_not_an_answer", Q("qc4", answer="evet"), now=T + 221, gets={TBD3: [G("# TBD\n- [qc4] var\n")]})
gate("remote_denied_actions_off_notifies", Q("qc4", answer="evet"), now=T + 230, actions=False)
gate("remote_denied_stale_queued", Q("qc5", answer="evet"), now=T + 240, status="stale")
gate("remote_unreadable_queued", Q("qc6", answer="evet"), now=T + 250, gets={TBD3: [({"ok": False}, 500)]})
gate("remote_conflict_queued", Q("qc7", answer="evet"), now=T + 260, gets={TBD3: [G("# TBD\n"), G("# TBD\nbaska\n")]})
gate("remote_write_failed_queued", Q("qc8", answer="evet"), now=T + 270, gets={TBD3: [G("# TBD\n"), G("# TBD\n")]}, posts=[{"ok": False}])
gate("remote_no_folder_queued", Q("qc9", answer="evet"), now=T + 280, sessions=[])
gate("remote_unknown_host_notifies_en", mkq("qc10", "p6", answer="evet"), now=T + 290, lang="en")
gate("remote_via_other_steward_index", mkq("qc11", "p3b", answer="evet"), now=T + 300, sessions=[row("p3b", cwd="/srv/p3b")],
     gets={"/srv/p3b/TOBEDECIDED.md": [G("# TBD\n"), G("# TBD\n")]})
gate("remote_brain_denied_queued_silent", Q("qc12", answered_by="brain", answer="bu işi şimdi şu şekilde yap lütfen derhal"),
     now=T + 310, status="stale")
gate("remote_creatable_missing_file", Q("qc13", answer="evet"), now=T + 320, gets={TBD3: [NF, NF, NF]})
gate("remote_requeue_replaces_entry", Q("qc5", answer="evet"), now=T + 330, status="stale", qs=[Q("qc5", answer="evet")])
gate("remote_tbd_written_todo_failed", Q("qc14"), now=T + 340,
     gets={TBD3: [G("# TBD\n"), G("# TBD\n")], TODO3: [G("# TODO\n"), G("# TODO\n")]}, posts=[{"ok": True}, {"ok": False}])
# ---- D) persist_only (`http_answer`) --------------------------------------------------------------------------------------
QS = [mkq("qd1", "p1", answer="tamam"), mkq("qd2", "p1", status="open"), mkq("qd3", "p1", answered_by="brain", answer="evet"),
      mkq("qd4", "p3", answer="evet")]


def po(name, data, now, **kw):
    run(name, lambda: ws.http_answer(data, "default"), now=now, qs=kw.pop("qs", QS), **kw)
    cases[-1]["kind"] = "persist_only"
    cases[-1]["data"] = data


po("po_unknown_id", {"persist_only": True, "id": "zzz"}, T + 400)
po("po_open_question", {"persist_only": True, "id": "qd2"}, T + 410)
po("po_numeric_id", {"persist_only": 1, "id": 12}, T + 420)
po("po_answered_local", {"persist_only": True, "id": "qd1"}, T + 430)
po("po_brain_short_empty", {"persist_only": "yes", "id": "qd3"}, T + 440)
po("po_remote_queued", {"persist_only": True, "id": "qd4"}, T + 450, status="stale")

# ---- E) yeniden deneme adımı (`_persist_retry_step_inner`) --------------------------------------------------------------------
RQ = [Q("qr1", answer="evet"), Q("qr2", answer="evet"), Q("qr3", answer="evet"), Q("qr4", answered_by="brain", answer="evet"),
      mkq("qr5", "p3", status="open"), Q("qr6"), mkq("qr7", "p5", answer="evet"), Q("qr8", answer="evet")]


def step(name, queue, now, **kw):
    run(name, lambda: ws._persist_retry_step_inner("default", now), now=now, queue=queue, qs=kw.pop("qs", RQ), **kw)
    cases[-1]["kind"] = "retry"


E = lambda first, nxt, tries=0, **k: {"first": first, "next": nxt, "tries": tries, **k}
OKG = {TBD3: [G("# TBD\n"), G("# TBD\n")]}
step("rs_empty_queue", {}, T + 500)
step("rs_none_due", {"qr1": E(T + 500, T + 900)}, T + 510)
step("rs_success_removes", {"qr1": E(T + 500, T + 560)}, T + 570, gets=OKG)
step("rs_fail_young_updates_entry", {"qr2": E(T + 600, T + 660)}, T + 670, status="stale")
step("rs_fail_again_backoff_240", {"qr2": E(T + 600, T + 660, 1)}, T + 680 + 120, status="stale")
step("rs_backoff_480", {"qr2": E(T + 600, T + 660, 2)}, T + 700, status="stale")
step("rs_backoff_capped_600", {"qr2": E(T + 600, T + 660, 3)}, T + 710, status="stale")
step("rs_notify_after_30min", {"qr2": E(T + 600, T + 660, 4)}, T + 600 + 1800, status="stale")
step("rs_no_second_notify", {"qr2": E(T + 600, T + 660, 5, notified=True)}, T + 600 + 2400, status="stale")
step("rs_notify_en", {"qr2": E(T + 600, T + 660, 1)}, T + 600 + 1900, status="stale", lang="en")
step("rs_give_up_after_day", {"qr2": E(T + 600, T + 660, 9, notified=True)}, T + 600 + 86400, status="stale")
step("rs_give_up_brain_silent", {"qr4": E(T + 600, T + 660, 9)}, T + 600 + 90000, status="stale")
step("rs_notify_brain_silent", {"qr4": E(T + 600, T + 660, 1)}, T + 600 + 2000, status="stale")
step("rs_question_missing_removed", {"qzz": E(T, T + 1)}, T + 5000)
step("rs_question_open_removed", {"qr5": E(T, T + 1)}, T + 5010)
step("rs_oldest_due_first", {"qr3": E(T + 100, T + 7000), "qr1": E(T + 100, T + 6000), "qr8": E(T + 100, T + 8000)}, T + 9000, gets=OKG)
step("rs_tie_by_qid", {"qr8": E(T + 100, T + 7000), "qr3": E(T + 100, T + 7000)}, T + 9000, gets=OKG)
step("rs_tbd_written_todo_ok_removes", {"qr6": E(T + 100, T + 7000)}, T + 9100,
     gets={TBD3: [G("# TBD\n"), G("# TBD\n")], TODO3: [G("# TODO\n"), G("# TODO\n")]})
step("rs_local_no_folder_retry_no_requeue", {"qr7": E(T + 100, T + 7000)}, T + 9200)
step("rs_local_write_error_retried", {"qr9": E(T + 100, T + 7000)}, T + 9250, qs=[mkq("qr9", "p1")])
step("rs_local_still_failing_notifies", {"qr9": E(T + 100, T + 7000)}, T + 9260, qs=[mkq("qr9", "p1", answer="başka bir iş yap ve rapor ver")], docs={"p1/TODO.md": {}})
gate("remote_changed_to_short_updates_todo", Q("qc20", answer="B"), now=T + 9270,
     gets={TBD3: [G("# TBD\n- Sahip cevabı (x) [qc20]: eski uzun cevap\n")] * 2, TODO3: [G("- [ ] (sahip cevabı qc20, x) eski uzun cevap\n")] * 2})
step("rs_missing_first_age_zero", {"qr2": {"next": T + 100, "tries": 0}}, T + 9300, status="stale")
step("rs_notified_already_stays", {"qr2": E(T + 100, T + 200, 2, notified=True)}, T + 100 + 4000, status="stale")
step("rs_tries_as_string", {"qr2": E(T + 100, T + 200, "2")}, T + 9500, status="stale")
step("rs_next_as_string_none_due", {"qr2": {"first": T, "next": "99999999999", "tries": 0}}, T + 9600)

shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seed": SEED, "seed_extra": SEED_EXTRA, "seed_docs": SEED_DOCS, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases))
for c in cases:
    print(c["name"], json.dumps(c["res"], ensure_ascii=False)[:160], "notes", len(c["notes"]), "git", len(c["git_log"]))
