"""Boşta kalan elle açılmış oturumu soru beklemeden benimseme (sahip 29 Kas: "sesim iş varsa yapmalı"; L2'nin 10 Kas kuralı
YALNIZ bu koşulda gevşer): kayıtlı ad kapalı + projede TEK elle açılmış çalışan oturum + açık sahipsiz iş + o oturum 6 saattir
boşta ve sahip girdisi yok. Her bilinmeyen kapalı tarafa düşer; geri alınan ad yeniden benimsenmez. Canlı servis YOK."""
import contextlib
import copy
import io
import json
import os
import sys
import time
import types
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from unittest import mock  # noqa: E402
from claudeops import bg_work, paths as paths_mod, settings, steward as sw  # noqa: E402
from claudeops.commands import steward as cli  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402
from claudeops.providers import claude_provider  # noqa: E402
from steward_testlib import _Tmp  # noqa: E402

NOW = 1_800_000_000.0
H = sw.MANUAL_HOLD_ASK_SECONDS
S = "sesim20261123"
ASK_TR = (f"sesim: kayıtlı oturum 'sesim' 6+ saattir çalışmıyor, projede sizin açtığınız '{S}' çalışıyor; değnekçi bu yüzden "
          f"projeye tur vermiyor. '{S}' izlensin mi (evet), yoksa beklensin mi (hayır)?")
ASK_EN = (f"sesim: the registered session 'sesim' has not run for 6+ h while your own session '{S}' works on the project, so the "
          f"steward gives it no tours. Should the steward track '{S}' (yes) or keep waiting (no)?")


def idle_view(name=S, **kw):
    base = dict(name=name, running=True, cli="claude", blueprint="sesim", busy=False, tmux=True,
                started_at=NOW - 10 * H, last_activity=NOW - H - 5, owner_input_at=NOW - H - 60)
    base.update(kw)
    return sw.SessionView(**base)


def world(owned=None, **kw):
    w = sw.world_for("default", sw.build_ownership_index({"default": ["sesim", "x"]}), "degnekci",
                     owned={"sesim": "sesim", "x": "x"} if owned is None else owned)
    for k, v in kw.items():
        setattr(w, k, v)
    return w


def question(answer="", qid="q1", text=ASK_TR, **kw):
    base = dict(status="answered" if answer else "open", answer=answer, answered_at=NOW - 100 if answer else 0.0,
                delivered_at=NOW - 50 if answer else 0.0, source=sw.OWNED_ADOPT_SOURCE)
    base.update(kw)
    return sw.Question(qid, "sesim", text, created_at=NOW - 200, **base)


class _Step(unittest.TestCase):
    def setUp(self):
        self.projects = {"sesim": sw.Project(name="sesim", phase="planned"), "x": sw.Project(name="x", phase="planned")}
        self.world = world()
        self.views = [idle_view()]
        self.state = {"owned": {"sesim": "sesim", "x": "x"}, "manual_hold": {"sesim": {"since": NOW - H, "session": S, "asked": True}}}
        self.questions = []
        self.asked_work = []
        self.asked_idle = []

    def step(self, mode="act", drain=False, open_work=3, confirmed=True, now=NOW, **kw):
        def work(p):
            self.asked_work.append(p)
            return open_work

        def idle(n):
            self.asked_idle.append(n)
            return confirmed
        return sw.manual_adopt_step(kw.get("state", self.state), kw.get("views", self.views), kw.get("world", self.world),
                                    kw.get("projects", self.projects), kw.get("questions", self.questions), now, mode, drain,
                                    kw.get("work_fn", work), kw.get("idle_fn", idle))

    def assertNotAdopted(self, **kw):
        before = copy.deepcopy(kw.get("state", self.state))
        state, done, dry, reverts = self.step(**kw)
        self.assertEqual((done, dry, reverts), ([], [], []))
        self.assertEqual(state, before)


class Adopt(_Step):
    def test_all_conditions_adopt_without_question(self):
        before = copy.deepcopy(self.state)
        state, done, dry, reverts = self.step()
        self.assertEqual(self.state, before)                # girdi değişmez
        self.assertEqual((dry, reverts), ([], []))
        self.assertEqual([(a.kind, a.name) for a in done], [("manual_adopt", S)])
        self.assertEqual(done[0].payload, {"project": "sesim", "session": S, "prev": "sesim", "idle_secs": H + 5, "open_work": 3,
                                           "question_ids": []})
        self.assertEqual(state["owned"], {"sesim": S, "x": "x"})
        self.assertEqual(state["manual_adopted"], {"sesim": {"session": S, "prev": "sesim", "at": NOW}})
        self.assertNotIn("sesim", state.get("manual_hold") or {})

    def test_open_question_does_not_delay_and_is_listed_for_closing(self):
        qs = [question(), question(qid="q2", text=ASK_EN), question(qid="q3", text="başka konu"),
              question(qid="q4", extra_texts=["ayrı bir soru"]), question(qid="q5", prev_texts=["ayrı bir soru"]),
              question(qid="q6", source="sesim")]
        _, done, _, _ = self.step(questions=qs[:2] + qs[3:])
        self.assertEqual(done[0].payload["question_ids"], ["q1", "q2"])      # karışmış/başka kaynaklı soru kapatılmaz

    def test_boundaries_are_exactly_the_hold_duration(self):
        for field in ("last_activity", "owner_input_at", "started_at"):
            self.assertEqual(len(self.step(views=[idle_view(**{field: NOW - H})])[1]), 1, field)
            self.assertNotAdopted(views=[idle_view(**{field: NOW - H + 1})])
        self.assertNotAdopted(state=dict(self.state, manual_hold={"sesim": {"since": NOW - H + 1, "session": S}}))

    def test_never_for_done_paused_only_task_or_remote_project(self):
        for kw in ({"phase": "done"}, {"phase": "paused"}, {"phase": "planned", "only_task": True},
                   {"phase": "planned", "host": "yuhem"}):
            self.assertNotAdopted(projects={"sesim": sw.Project(name="sesim", **kw)})
        self.assertNotAdopted(projects={})
        self.assertNotAdopted(world=world(hosts={"sesim": "yuhem"}))
        self.assertNotAdopted(world=world(unavailable=frozenset({"sesim"})))
        self.assertNotAdopted(views=[idle_view(host="yuhem")])

    def test_planning_phase_adopts(self):
        self.assertEqual(len(self.step(projects={"sesim": sw.Project(name="sesim", phase="planning")})[1]), 1)

    def test_needs_closed_registered_name(self):
        self.assertNotAdopted(views=self.views + [idle_view("sesim", blueprint=None)])
        for owned in ({"sesim": ""}, {}):
            self.assertNotAdopted(world=world(owned), state=dict(self.state, owned=owned))
        self.assertNotAdopted(state=dict(self.state, owned={"sesim": "baska"}))      # kayıt tick içinde değişmiş
        self.assertNotAdopted(state=dict(self.state, owned="bozuk"))
        # projeye çözülmeyen bir ada elle kayıt verilmiş ve o ad çalışıyor: yine "kayıtlı ad kapalı" değil
        self.assertNotAdopted(world=world({"sesim": "elde"}), state=dict(self.state, owned={"sesim": "elde"}),
                              views=self.views + [idle_view("elde", blueprint=None)])
        # kayıtlı ad görünümde ama çalışmıyor: koşul sağlanır
        self.assertEqual(len(self.step(views=self.views + [idle_view("sesim", running=False)])[1]), 1)

    def test_exactly_one_manual_session(self):
        self.assertNotAdopted(views=self.views + [idle_view("sesim20261124")])
        self.assertNotAdopted(views=self.views + [idle_view("sesim20261124", busy=True, blueprint=None)])
        self.assertNotAdopted(views=self.views + [idle_view("baska", blueprint="sesim", cli="codex")])
        self.assertNotAdopted(views=[])
        self.assertNotAdopted(views=[idle_view(running=False)])

    def test_session_signals_fail_closed(self):
        bad = [{"cli": "codex"}, {"cli": "ucli"}, {"tmux": False}, {"host": "yuhem"}, {"busy": True}, {"busy": None}, {"subagent_active": True},
               {"subagent_active": True, "shell_only_stale": True}, {"subagent_unknown": True}, {"question_open": True},
               {"waiting_for": "permission prompt"}, {"last_activity": 0.0}, {"last_activity": NOW - 60},
               {"started_at": 0.0}, {"owner_input_at": 0.0}, {"owner_input_at": NOW - 60}]
        for kw in bad:
            with self.subTest(kw):
                self.assertNotAdopted(views=[idle_view(**kw)])

    def test_recent_or_unreadable_directive_stamp(self):
        for v in (NOW - 60, "x", None, True):
            self.assertNotAdopted(state=dict(self.state, last_directive_at={S: v}))
        self.assertEqual(len(self.step(state=dict(self.state, last_directive_at={S: NOW - H, "x": NOW}))[1]), 1)
        self.assertNotAdopted(state=dict(self.state, last_directive_at="bozuk"))

    def test_hold_record_required(self):
        for hold in (None, {}, "bozuk", {"sesim": "bozuk"}, {"sesim": {"session": S}}, {"sesim": {"since": "x", "session": S}},
                     {"sesim": {"since": True, "session": S}}, {"sesim": {"since": float("nan"), "session": S}},
                     {"sesim": {"since": 0, "session": S}}, {"sesim": {"since": NOW - 3 * H, "session": "eski"}}):
            with self.subTest(hold=hold):
                state, done, _, _ = self.step(state=dict(self.state, manual_hold=hold))
                self.assertEqual(done, [])
                self.assertEqual(state["owned"]["sesim"], "sesim")

    def test_open_work_required_and_unknown_is_no(self):
        for n in (0, None, -1):
            self.assertNotAdopted(open_work=n)
        self.assertNotAdopted(work_fn=None)

        def boom(p):
            raise OSError("okunamadı")
        self.assertNotAdopted(work_fn=boom)

    def test_confirmation_required(self):
        for c in (False, None, "evet", 1):
            self.assertNotAdopted(confirmed=c)
        self.assertNotAdopted(idle_fn=None)

        def boom(n):
            raise OSError("okunamadı")
        self.assertNotAdopted(idle_fn=boom)

    def test_callbacks_only_for_candidates(self):
        self.step(views=[idle_view(busy=True)])
        self.assertEqual((self.asked_work, self.asked_idle), ([], []))
        self.step(open_work=0)
        self.assertEqual((self.asked_work, self.asked_idle), (["sesim"], []))

    def test_drain_takes_nothing_new(self):
        self.assertNotAdopted(drain=True)

    def test_observe_mode_reports_once_and_writes_no_ownership(self):
        self.assertIn("manual_adopt", sw.OBSERVE_SKIPPED)
        state, done, dry, _ = self.step(mode="observe")
        self.assertEqual((done, [(a.kind, a.name) for a in dry]), ([], [("manual_adopt", S)]))
        self.assertEqual(state["owned"], self.state["owned"])
        self.assertEqual(state["manual_hold"], self.state["manual_hold"])
        self.assertNotIn("manual_adopted", state)
        _, done, dry, _ = self.step(mode="observe", state=state, now=NOW + 60)
        self.assertEqual((done, dry), ([], []))
        self.assertEqual(self.step(mode="bilinmeyen")[1], [])


class Refusals(_Step):
    def test_negative_answer_blocks_that_name_forever(self):
        real = ('hayır. Sahip (29 Kas): "line yuhem lokal hali" ve "Dokunma, benim elimde": oturuma değnekçi dokunmasın.')
        for answer in (real, "hayır", "Dokunma", "belki", "(sahip adına cops) hayır, beklesin", "evet ama sonra, hayır"):
            for text in (ASK_TR, ASK_EN):
                if answer == "evet ama sonra, hayır":
                    continue
                with self.subTest(answer=answer, text=text[:30]):
                    self.assertNotAdopted(questions=[question(answer, text=text, answered_at=NOW - 90 * 86400)])

    def test_affirmative_or_other_session_does_not_block(self):
        for q in (question("evet"), question('evet. Sahip (29 Kas): "İzlensin".'),
                  question("hayır", text=ASK_TR.replace(S, "sesim20261001")), question("hayır", source="sesim", text="başka konu"),
                  question(sw.OWNED_AUTO_ADOPT_ANSWER, answered_by="motor")):
            with self.subTest(q.answer):
                self.assertEqual(len(self.step(questions=[q])[1]), 1)

    def test_refusal_found_in_merged_texts_and_unknown_format(self):
        self.assertNotAdopted(questions=[question("hayır", text="yeni metin", prev_texts=[ASK_TR])])
        self.assertNotAdopted(questions=[question("hayır", text="yeni metin", extra_texts=[ASK_EN])])
        self.assertNotAdopted(questions=[question("hayır", text="biçimi tanınmayan izleme sorusu")])
        self.assertNotAdopted(questions=[question("hayır", source="sesim", text=ASK_TR)])

    def test_other_project_answer_ignored(self):
        q = question("hayır")
        q.project = "x"
        self.assertEqual(len(self.step(questions=[q])[1]), 1)

    def test_deferred_and_pending_answers_hold(self):
        self.assertNotAdopted(questions=[question(deferred_until=NOW - 5)])
        self.assertNotAdopted(questions=[question("evet", delivered_at=0.0)])      # cevap yolu bu tick işlesin
        self.assertNotAdopted(questions=[question("evet", delivered_at=0.0, text=ASK_TR.replace(S, "eski"))])

    def test_block_list(self):
        for block in ({"sesim": [S]}, {"sesim": "bozuk"}, "bozuk", [S]):
            self.assertNotAdopted(state=dict(self.state, manual_block=block))
        for block in ({"sesim": ["baska"]}, {"x": [S]}, {}, None):
            self.assertEqual(len(self.step(state=dict(self.state, manual_block=block))[1]), 1, block)

    def test_later_no_untracks_and_never_readopts(self):
        state = self.step()[0]
        w = world({"sesim": S, "x": "x"})
        no = question("hayır", answered_at=NOW + 30, delivered_at=0.0)
        before = copy.deepcopy(state)
        s2, done, _, reverts = self.step(state=state, world=w, questions=[no], now=NOW + 60)
        self.assertEqual(state, before)
        self.assertEqual(done, [])
        self.assertEqual(reverts, [{"project": "sesim", "session": S, "question_id": "q1", "untracked": True}])
        self.assertEqual(s2["owned"]["sesim"], "")
        self.assertEqual(s2["manual_block"], {"sesim": [S]})
        self.assertNotIn("sesim", s2.get("manual_adopted") or {})
        # kayıt sonradan eski ada dönse ve soru kaydı silinse de engel listesi tutar
        s3 = dict(s2, owned={"sesim": "sesim"}, manual_hold=self.state["manual_hold"])
        self.assertNotAdopted(state=s3, now=NOW + 120)

    def test_no_before_adoption_or_motor_close_does_not_untrack(self):
        state = self.step()[0]
        w = world({"sesim": S, "x": "x"})
        for q in (question("hayır", answered_at=NOW - 30), question(sw.OWNED_AUTO_ADOPT_ANSWER, answered_at=NOW + 1),
                  question("evet", answered_at=NOW + 30), question("hayır", answered_at=NOW + 30, text=ASK_TR.replace(S, "eski"))):
            self.assertNotAdopted(state=state, world=w, questions=[q], now=NOW + 60)

    def test_later_no_after_record_moved_blocks_only(self):
        state = self.step()[0]
        state["owned"]["sesim"] = "sesim20261201"
        s2, _, _, reverts = self.step(state=state, world=world({"sesim": "sesim20261201"}), now=NOW + 60, drain=True,
                                      questions=[question("hayır", answered_at=NOW + 30)])
        self.assertEqual(reverts[0]["untracked"], False)
        self.assertEqual(s2["owned"]["sesim"], "sesim20261201")
        self.assertEqual(s2["manual_block"], {"sesim": [S]})

    def test_revert_applies_in_observe_mode_too(self):
        state = self.step()[0]
        _, _, _, reverts = self.step(mode="observe", state=state, world=world({"sesim": S}), now=NOW + 60,
                                     questions=[question("hayır", answered_at=NOW + 30)])
        self.assertTrue(reverts[0]["untracked"])


class Override(unittest.TestCase):
    """`cops steward owned set|clear`: otomatik benimsemeyi geri almak."""
    ADOPTED = {"owned": {"sesim": S}, "manual_adopted": {"sesim": {"session": S, "prev": "sesim", "at": NOW}}}

    def test_clear_after_auto_adopt_means_owners_session(self):
        before = copy.deepcopy(self.ADOPTED)
        st, blocked = sw.owned_override(self.ADOPTED, "sesim", None)
        self.assertEqual(self.ADOPTED, before)
        self.assertEqual((st["owned"], blocked), ({"sesim": ""}, S))
        self.assertEqual(st["manual_block"], {"sesim": [S]})
        self.assertNotIn("sesim", st.get("manual_adopted") or {})
        # "" kaydı: ilk görüş kuralı (`update_owned`) geri alınan adı yeniden benimsemez
        w = world({"sesim": ""})
        owned, changes = sw.update_owned(st["owned"], [idle_view()], w, {"sesim": sw.Project(name="sesim")}, NOW)
        self.assertEqual((owned["sesim"], changes), ("", []))

    def test_set_back_blocks_undone_name(self):
        st, blocked = sw.owned_override(self.ADOPTED, "sesim", "sesim")
        self.assertEqual((st["owned"], blocked, st["manual_block"]), ({"sesim": "sesim"}, S, {"sesim": [S]}))

    def test_set_same_name_keeps_adoption(self):
        st, blocked = sw.owned_override(self.ADOPTED, "sesim", S)
        self.assertEqual((blocked, st["manual_adopted"], st.get("manual_block")), ("", self.ADOPTED["manual_adopted"], None))

    def test_ordinary_set_and_clear_unchanged(self):
        st, blocked = sw.owned_override({"owned": {"a": "a1"}}, "a", "a2")
        self.assertEqual((st, blocked), ({"owned": {"a": "a2"}}, ""))
        st, blocked = sw.owned_override({"owned": {"a": "a1", "b": "b"}}, "a", None)
        self.assertEqual(st["owned"], {"b": "b"})      # kayıt silinir (ilk görüşte tek oturum benimsenir)
        self.assertEqual((blocked, st["manual_block"]), ("a1", {"a": ["a1"]}))   # yalnız boşta-benimseme engeli
        st, blocked = sw.owned_override({}, "a", None)
        self.assertEqual((st, blocked), ({"owned": {}}, ""))

    def test_second_clear_does_not_hand_the_undone_name_back(self):
        st, _ = sw.owned_override(self.ADOPTED, "sesim", None)
        st2, blocked = sw.owned_override(st, "sesim", None)
        self.assertEqual((st2["owned"], blocked, st2["manual_undone"]), ({"sesim": ""}, "", ["sesim"]))
        st3, _ = sw.owned_override(st2, "sesim", "sesim")          # `set` işareti kaldırır
        self.assertEqual(st3["manual_undone"], [])
        st4, _ = sw.owned_override(st3, "sesim", None)
        self.assertNotIn("sesim", st4["owned"])
        # engel listesi olan ama geri almadan gelmeyen "" kaydı eskisi gibi silinir
        st5, _ = sw.owned_override({"owned": {"a": ""}, "manual_block": {"a": ["x"]}}, "a", None)
        self.assertEqual(st5["owned"], {})
        self.assertNotIn("manual_undone", st5)

    def test_stale_adoption_record_is_not_an_undo(self):
        st, _ = sw.owned_override({"owned": {"sesim": "sesim2"}, "manual_adopted": self.ADOPTED["manual_adopted"]}, "sesim", None)
        self.assertEqual(st["owned"], {})
        self.assertNotIn("sesim", st.get("manual_adopted") or {})

    def test_block_list_no_duplicates_and_bounded(self):
        st = {"owned": {"a": "n0"}, "manual_block": {"a": [f"o{i}" for i in range(sw.MANUAL_BLOCK_KEEP)] }}
        st, _ = sw.owned_override(st, "a", None)
        self.assertEqual(len(st["manual_block"]["a"]), sw.MANUAL_BLOCK_KEEP)
        self.assertEqual(st["manual_block"]["a"][-1], "n0")
        st["owned"] = {"a": "n0"}
        st, _ = sw.owned_override(st, "a", None)
        self.assertEqual(st["manual_block"]["a"].count("n0"), 1)


class Texts(unittest.TestCase):
    def test_notice_has_undo_command(self):
        tr = sw.manual_adopt_notice("sesim", "sesim", S, 4, "iso", "tr")
        self.assertIn(f"'{S}'", tr)
        self.assertIn("py/cops steward -s iso owned clear sesim", tr)
        self.assertIn("4 açık iş", tr)
        en = sw.manual_adopt_notice("sesim", "sesim", S, 4, "default", "en")
        self.assertIn("py/cops steward owned clear sesim", en)
        self.assertIn("6+ h", en)

    def test_close_answer_is_neither_yes_nor_hold(self):
        a = sw.OWNED_AUTO_ADOPT_ANSWER
        self.assertFalse(sw.is_open_answer(a))
        self.assertIsNone(sw.HOLD_ANSWER_RE.search(a))
        self.assertFalse(sw.is_defer_answer(a))

    def test_ask_texts_carry_the_recognised_marks(self):
        w = world()
        hold = {"sesim": {"since": NOW - H, "session": S}}
        for lang in ("tr", "en"):
            _, asks, _ = sw.manual_hold_step(hold, [idle_view()], w, {"sesim": sw.Project(name="sesim")}, [], NOW, lang)
            self.assertTrue(any(f"{m}{S}'" in asks[0]["text"] for m in sw.MANUAL_ASK_MARKS), lang)

    def test_motor_close_never_swallows_a_new_ask(self):
        q = question(sw.OWNED_AUTO_ADOPT_ANSWER, answered_at=NOW - 60)
        new = ASK_TR.replace(S, "sesim20261124")
        self.assertIsNone(sw.find_answered_duplicate([q], "sesim", new, NOW))
        q.answer = "hayır"
        self.assertIs(sw.find_answered_duplicate([q], "sesim", new, NOW), q)     # diğer cevaplar eskisi gibi


class IdleConfirmed(_Tmp):
    """`web_steward._idle_confirmed_of`: benimsemeden önceki sıkı doğrulama (süreç kaydı `idle` + kendi transkriptinde eski
    sahip girdisi). Her bilinmeyen = hayır."""
    def setUp(self):
        super().setUp()
        self.sess = os.path.join(self.dir.name, "sessions")
        self.proj = os.path.join(self.dir.name, "cc-projects")
        self.cwd = "/tmp/sesim"
        self.tdir = os.path.join(self.proj, claude_provider._encode_cwd(self.cwd))
        os.makedirs(self.sess)
        os.makedirs(self.tdir)
        self.pid = os.getpid()
        self.live = types.SimpleNamespace(name=S, cli="claude", pid=self.pid, cwd=self.cwd, sid=None)
        for target, attr, val in ((paths_mod, "SESSIONS_DIR", self.sess), (claude_provider, "SESSIONS_DIR", self.sess),
                                  (claude_provider, "PROJECTS_DIR", self.proj), (ws, "_running", lambda n: self.live if n == S else None)):
            p = mock.patch.object(target, attr, val)
            p.start()
            self.addCleanup(p.stop)
        self.now = time.time()
        self.record()
        self.transcript("sid-1", self.now - H - 60)

    def record(self, status="idle", sid="sid-1", **extra):
        rec = dict(pid=self.pid, sessionId=sid, procStart=paths_mod.proc_stat_fields(self.pid)[19], status=status, **extra)
        with open(os.path.join(self.sess, f"{self.pid}.json"), "w") as f:
            json.dump(rec, f)

    def transcript(self, sid, human_at, extra=()):
        rows = []
        if human_at:
            stamp = time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(human_at))
            rows.append({"type": "user", "timestamp": stamp, "origin": {"kind": "human"}, "message": {"content": "selam"}})
        rows.append({"type": "assistant", "message": {"id": "m1", "content": [{"type": "text", "text": "tamam"}]}})
        with open(os.path.join(self.tdir, f"{sid}.jsonl"), "w") as f:
            f.write("".join(json.dumps(r) + "\n" for r in rows + list(extra)))

    def ok(self, name=S):
        return ws._idle_confirmed_of(self.now)(name)

    def test_idle_with_old_owner_input(self):
        self.assertIs(self.ok(), True)

    def test_unknown_or_closed_session(self):
        self.assertIs(self.ok("yok"), False)
        self.live.cli = "codex"
        self.assertIs(self.ok(), False)

    def test_record_must_say_idle(self):
        for status in ("busy", "shell", "waiting", "", "baska"):
            self.record(status, waitingFor="permission prompt" if status == "waiting" else "")
            self.assertIs(self.ok(), False, status)
        os.unlink(os.path.join(self.sess, f"{self.pid}.json"))
        self.assertIs(self.ok(), False)

    def test_owner_input_unknown_recent_or_dialog_open(self):
        self.transcript("sid-1", 0)
        self.assertIs(self.ok(), False)
        self.transcript("sid-1", self.now - 60)
        self.assertIs(self.ok(), False)
        ask = {"type": "assistant", "message": {"id": "m2", "content": [{"type": "tool_use", "name": "AskUserQuestion", "id": "t1"}]}}
        self.transcript("sid-1", self.now - H - 60, [ask])
        self.assertIs(self.ok(), False)
        os.unlink(os.path.join(self.tdir, "sid-1.jsonl"))
        self.assertIs(self.ok(), False)

    def test_sibling_transcript_is_not_evidence(self):
        os.unlink(os.path.join(self.tdir, "sid-1.jsonl"))
        self.transcript("kardes", self.now - H - 60)
        self.assertIs(self.ok(), False)

    def test_current_conversation_needs_own_input_and_launch_sid_counts(self):
        self.live.sid = "eski"
        self.transcript("eski", self.now - H - 60)
        self.transcript("sid-1", 0)       # /clear sonrası yeni konuşma: kendi girdisi bilinmiyor
        self.assertIs(self.ok(), False)
        self.transcript("sid-1", self.now - H - 60)
        self.assertIs(self.ok(), True)
        self.transcript("eski", self.now - 60)
        self.assertIs(self.ok(), False)

    def test_probe_error_is_no(self):
        with mock.patch.object(bg_work, "session_record_status", side_effect=RuntimeError("x")):
            self.assertIs(self.ok(), False)


class Apply(_Tmp):
    """Uygulayıcı + CLI: sahiplik kaydı, TEK bildirim, olay kaydı, açık sorunun kapanışı, geri alma."""
    def setUp(self):
        super().setUp()
        sw.save_projects({"sesim": sw.Project(name="sesim", phase="planned")})
        sw.save_state({"owned": {"sesim": "sesim"}, "manual_hold": {"sesim": {"since": NOW - H, "session": S, "asked": True}}})
        self.paths = sw.paths_for("default")
        self.views = [idle_view()]
        self.sent = []
        self.work = 2
        self.confirmed = True
        for attr, val in (("_notify", lambda c, t, click="": self.sent.append(t) or True),
                          ("_open_work_gated_of", lambda projects: lambda p: self.work),
                          ("_idle_confirmed_of", lambda now: lambda n: self.confirmed)):
            p = mock.patch.object(ws, attr, val)
            p.start()
            self.addCleanup(p.stop)
        ws._reset_contexts()
        self.addCleanup(ws._reset_contexts)

    def tick(self, now=NOW, mode="act", lang="tr"):
        """Tick'teki sıra: önce benimseme, sonra soru yolu."""
        cfg = sw.Config(mode=mode, lang=lang)
        w = ws._world("default")
        projects = sw.load_projects()
        w = ws._maintain_manual_adopt(self.views, projects, w, self.paths, "default", now, cfg)
        return ws._maintain_manual_hold(self.views, projects, w, self.paths, "default", now, cfg)

    def events(self, kind):
        return [e for e in sw.tail_log(200) if e.get("event") == kind]

    def cli(self, *argv):
        action, *rest = argv
        args = types.SimpleNamespace(steward="default", action=action, project=rest[0] if rest else "",
                                     session=rest[1] if len(rest) > 1 else "")
        out = io.StringIO()
        with mock.patch.object(cli, "_sid", lambda a: "default"), contextlib.redirect_stdout(out):
            self.assertEqual(cli.cmd_owned(args), 0)
        return out.getvalue()

    def test_adopts_once_notifies_once_closes_question(self):
        q = sw.add_question("sesim", ASK_TR, source=sw.OWNED_ADOPT_SOURCE, options=["evet", "hayır"])
        w = self.tick()
        self.assertEqual(w.owned["sesim"], S)
        self.assertEqual(w.session_class(S, "sesim"), "own")
        self.tick(NOW + 60)
        self.assertEqual(sw.load_state()["owned"]["sesim"], S)
        self.assertEqual(len(self.sent), 1)
        self.assertTrue(self.sent[0].startswith("[sesim] "))
        self.assertIn("py/cops steward owned clear sesim", self.sent[0])
        got = next(x for x in sw.load_questions() if x.id == q.id)
        self.assertEqual((got.status, got.answered_by, got.answer), ("answered", "motor", sw.OWNED_AUTO_ADOPT_ANSWER))
        self.assertTrue(got.delivered_at)
        self.assertEqual([(e["project"], e["session"], e["prev"]) for e in self.events("manual_adopt")], [("sesim", S, "sesim")])
        self.assertEqual([(e["name"], e["how"]) for e in self.events("owned")], [(S, "auto_adopt")])
        self.assertEqual(self.events("manual_hold_ask"), [])

    def test_no_question_is_opened_when_conditions_hold_at_six_hours(self):
        sw.save_state({"owned": {"sesim": "sesim"}, "manual_hold": {"sesim": {"since": NOW - H, "session": S}}})
        self.tick()
        self.assertEqual(sw.load_questions(), [])
        self.assertEqual(len(self.sent), 1)

    def test_conditions_not_met_keeps_old_question_path(self):
        sw.save_state({"owned": {"sesim": "sesim"}, "manual_hold": {"sesim": {"since": NOW - H, "session": S}}})
        self.work = 0
        w = self.tick()
        self.assertEqual(w.owned["sesim"], "sesim")
        self.assertEqual([q.source for q in sw.load_questions()], [sw.OWNED_ADOPT_SOURCE])
        self.assertEqual(self.events("manual_adopt"), [])

    def test_observe_mode_writes_nothing(self):
        w = self.tick(mode="observe")
        self.assertEqual(w.owned["sesim"], "sesim")
        self.assertEqual(sw.load_state()["owned"], {"sesim": "sesim"})
        self.assertEqual(self.sent, [])
        self.assertEqual([e["name"] for e in self.events("would:manual_adopt")], [S])

    def test_cli_clear_undoes_and_stays_undone(self):
        self.tick()
        out = self.cli("clear", "sesim")
        self.assertIn(S, out)
        self.assertEqual(sw.load_state()["owned"]["sesim"], "")
        self.cli("clear", "sesim")
        self.assertEqual(sw.load_state()["owned"]["sesim"], "")
        for i in range(1, 4):
            self.tick(NOW + i * 2 * H)
        self.assertEqual(sw.load_state()["owned"]["sesim"], "")
        self.assertEqual(len(self.sent), 1)

    def test_cli_set_back_undoes_and_stays_undone(self):
        self.tick()
        self.cli("set", "sesim", "sesim")
        w = self.tick(NOW + 60)       # süre yeniden başlar
        self.tick(NOW + 60 + 2 * H)
        self.assertEqual(w.owned["sesim"], "sesim")
        self.assertEqual(sw.load_state()["owned"]["sesim"], "sesim")
        self.assertEqual(len(self.events("manual_adopt")), 1)

    def test_later_owner_no_untracks(self):
        t = time.time()
        sw.save_state({"owned": {"sesim": "sesim"}, "manual_hold": {"sesim": {"since": t - H, "session": S}}})
        self.views = [idle_view(started_at=t - 10 * H, last_activity=t - H - 5, owner_input_at=t - H - 60)]
        q = sw.add_question("sesim", ASK_TR, source=sw.OWNED_ADOPT_SOURCE, options=["evet", "hayır"])
        self.assertEqual(self.tick(t).owned["sesim"], S)
        time.sleep(0.01)
        sw.answer_question(q.id, "hayır", by="owner_cli")
        w = self.tick(time.time())
        self.assertEqual(w.owned["sesim"], "")
        self.assertEqual(sw.load_state()["owned"]["sesim"], "")
        self.assertEqual([e["session"] for e in self.events("manual_adopt_reverted")], [S])
        self.assertTrue(next(x for x in sw.load_questions() if x.id == q.id).delivered_at)

    def test_error_leaves_world_unchanged(self):
        with mock.patch.object(sw, "manual_adopt_step", side_effect=RuntimeError("x")):
            self.assertEqual(self.tick().owned["sesim"], "sesim")

    def test_tick_runs_adoption_before_the_question(self):
        settings.save_settings({"steward": {"enabled": "on", "mode": "act", "card_refresh": "off"}})
        sw.save_state({"owned": {"sesim": "sesim"}, "manual_hold": {"sesim": {"since": time.time() - H - 5, "session": S}}})
        now = time.time()
        views = [idle_view(busy=False, started_at=now - 10 * H, last_activity=now - H - 5, owner_input_at=now - H - 60)]
        with mock.patch.object(ws, "_collect_views", lambda cfg: views), mock.patch.object(ws, "_running", lambda n: None), \
                mock.patch.object(ws, "_apply", lambda *a, **k: {"ok": True}), \
                mock.patch.object(ws, "maybe_daily_summary", lambda c, n: None):
            ws.tick_once("test", cards=False)
        self.assertEqual(sw.load_state()["owned"]["sesim"], S)
        self.assertEqual([q for q in sw.load_questions() if q.source == sw.OWNED_ADOPT_SOURCE], [])


if __name__ == "__main__":
    unittest.main()
