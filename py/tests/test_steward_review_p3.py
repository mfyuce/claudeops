"""rsstew incelemesi 22 Ara 2026, Parça 3 (web_steward.py 6300-son) düzeltmelerinin testleri. Canlı tmux/CLI/ağ YOK.
Çalıştırma: python3 -m unittest discover -s py/tests"""
import json
import os
import subprocess
import sys
import threading
import time
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from steward_testlib import _Tmp  # noqa: E402
from test_steward_remote import HOST, _row  # noqa: E402
from test_steward_remote_destructive import _Destructive, _facts  # noqa: E402
from claudeops import atomic_json, settings, statedocs, steward as sw, steward_jobs as sj, store  # noqa: E402
from claudeops.commands import mcp_steward, steward as cli, web_steward as ws  # noqa: E402


class _Local(_Tmp):
    """Yerel proje `ncs`, act kipi. `_act` çağrıları `self.acts`, telefon bildirimleri `self.notes`; proje klasörü `self.cwd`."""

    def setUp(self):
        super().setUp()
        ws._reset_contexts()
        self.addCleanup(ws._reset_contexts)
        self.acts, self.notes, self.fleet = [], [], {}
        self.cwd = os.path.join(self.dir.name, "ncs")
        os.makedirs(self.cwd)
        settings.save_settings({"steward": {"enabled": "on", "mode": "act"}})
        sw.upsert_project("ncs", phase="planned", kind="article", goal="ESKI AMAC")
        for p in (mock.patch.object(ws, "_act", self._act),
                  mock.patch.object(ws, "_scan", lambda: []),
                  mock.patch.object(ws, "find_sessions", lambda **k: []),
                  mock.patch.object(ws, "_cwd_resolver", lambda: (lambda n: self.cwd if n == "ncs" else "")),
                  mock.patch.object(ws, "notify_phone", lambda text, **k: self.notes.append(text) or True)):
            p.start()
            self.addCleanup(p.stop)

    def _act(self, what, *a, **k):
        self.acts.append((what,) + a)
        return self.fleet if what == "fleet_status" else {"ok": True}

    def doc(self, name, text=None, mode="w"):
        path = os.path.join(self.cwd, name)
        if text is not None:
            with open(path, mode, **({} if "b" in mode else {"encoding": "utf-8"})) as f:
                f.write(text)
        with open(path, "rb") as f:
            return f.read().decode("utf-8", "surrogateescape")


class HumanStopAfterHandoverTest(_Local):
    """P3-01: devir gittikten sonraki kayıt hatası düz öldürmeye (None) düşmez."""

    def test_record_failure_is_handover_failed_not_none(self):
        for err in (sw.LockTimeout("x"), OSError(28, "ENOSPC")):
            self.acts.clear()
            with mock.patch.object(sw, "save_state", side_effect=err):
                r = ws.human_stop_with_ho("ncs")
            self.assertEqual([a[0] for a in self.acts], ["handover"])
            self.assertIsNotNone(r)
            self.assertEqual((r["ok"], r["code"], r["suggest"]), (False, "handover_failed", "force"))
        r = ws.human_stop_with_ho("ncs")                   # yeniden deneme: devir yeniden istenir, iz yazılır
        self.assertTrue(r["ok"], r)
        self.assertEqual(sw.load_state()["ho_close"], {"ncs": "ncs"})

    def test_one_failed_write_is_retried(self):
        real, n = sw.save_state, []

        def flaky(*a, **k):
            n.append(1)
            if len(n) == 1:
                raise sw.LockTimeout("x")
            return real(*a, **k)
        with mock.patch.object(sw, "save_state", flaky):
            self.assertTrue(ws.human_stop_with_ho("ncs")["ok"])
        self.assertIn("ncs", sw.load_state()["ho_pending"])

    def test_error_inside_http_stop_is_not_none(self):
        with mock.patch.object(ws, "_local_handover", side_effect=RuntimeError("boom")):
            self.assertEqual(ws.human_stop_with_ho("ncs")["code"], "handover_failed")


class BrainLateAnswerTest(_Local):
    """P3-02: beynin geç cevabı sahibin cevabını ezmez, oturuma ikinci cevap gitmez."""

    def brain(self, qid, text="A ile devam"):
        return ws.http_answer({"id": qid, "answer": text, "actor": "brain"})

    def test_owner_answer_survives(self):
        q = sw.add_question("ncs", "hangi sira?", source="ncs", routine=True)
        self.assertTrue(ws.http_answer({"id": q.id, "answer": "B ile basla"})["ok"])
        sw.mark_delivered(q.id)
        r = self.brain(q.id)
        self.assertEqual((r["ok"], r.get("code")), (False, "already_answered"))
        got = sw.find_question(q.id)
        self.assertEqual((got.answer, got.answered_by), ("B ile basla", "owner_panel"))
        self.assertTrue(got.delivered_at)

    def test_red_on_a_closed_job_request_opens_no_owner_question(self):
        q = sw.add_question("ncs", sw.JOB_REQUEST_PREFIX + "embed x.txt", source="ncs", routine=True)
        ws.http_answer({"id": q.id, "answer": "gerek kalmadi"})
        self.assertEqual(self.brain(q.id, "RED: katalogda boyle bir tur yok").get("code"), "already_answered")
        self.assertEqual([x.id for x in sw.load_questions()], [q.id])

    def test_answered_between_the_check_and_the_write(self):
        q = sw.add_question("ncs", "hangi sira?", source="ncs", routine=True)
        gate = sw.job_request_gate

        def owner_first(*a):
            sw.answer_question(q.id, "B", by="owner_panel")
            return gate(*a)
        with mock.patch.object(sw, "job_request_gate", owner_first):
            self.assertEqual(self.brain(q.id).get("code"), "already_answered")
        self.assertEqual(sw.find_question(q.id).answer, "B")

    def test_open_routine_question_is_still_answered(self):
        q = sw.add_question("ncs", "hangi sira?", source="ncs", routine=True)
        self.assertTrue(self.brain(q.id)["ok"])
        self.assertEqual(sw.find_question(q.id).answered_by, "brain")


class RegisterExistingTest(_Local):
    """P3-03: kayıtlı projeye yeniden `register` verilmeyen alanları ezmez, beynin faz kapısını aşmaz."""

    def reg(self, **kw):
        return ws.http_register(dict({"name": "ncs", "cwd": self.cwd}, **kw))

    def shown(self):
        p = sw.load_projects()["ncs"]
        return p.phase, p.kind, p.goal

    def test_brain_cannot_set_an_owner_phase(self):
        for phase in ("done", "idea", "paused"):
            r = self.reg(phase=phase, goal="YENI", actor="brain")
            self.assertFalse(r["ok"], r)
            self.assertIn("brain cannot set phase", r["error"])
        self.assertEqual(self.shown(), ("planned", "article", "ESKI AMAC"))
        self.assertFalse(os.path.exists(os.path.join(self.cwd, "GOAL.md")))      # yan etkiden ÖNCE

    def test_omitted_fields_survive_for_brain_and_human(self):
        for actor in ("brain", ""):
            sw.upsert_project("ncs", phase="paused")
            self.assertTrue(self.reg(actor=actor, priority=2)["ok"])
            self.assertEqual(self.shown(), ("paused", "article", "ESKI AMAC"))

    def test_human_explicit_fields_are_written(self):
        self.assertTrue(self.reg(phase="done", goal="YENI")["ok"])
        self.assertEqual(self.shown(), ("done", "article", "YENI"))

    def test_same_register_twice_adds_the_goal_once(self):
        self.reg(goal="YENI")
        self.reg(goal="YENI")
        self.assertEqual(self.doc("GOAL.md").count("YENI"), 1)
        self.reg(goal="BASKA")
        self.assertIn("BASKA", self.doc("GOAL.md"))

    def test_same_named_resources_do_not_overwrite_each_other(self):
        """F10-6: aynı adlı iki kaynak ve projede önceden duran dosya; üç içerik de kalır, bağın hedefi yazılmaz."""
        kay = os.path.join(self.cwd, "kaynaklar")
        os.makedirs(kay)
        srcs = []
        for d, text in (("a", "A"), ("b", "B")):
            os.makedirs(os.path.join(self.dir.name, d))
            srcs.append(os.path.join(self.dir.name, d, "notlar.md"))
            with open(srcs[-1], "w") as f:
                f.write(text)
        with open(os.path.join(kay, "notlar.md"), "w") as f:
            f.write("PROJE")
        want = {"notlar.md": "PROJE", "notlar-2.md": "A", "notlar-3.md": "B"}
        for _ in range(2):                    # yinelenen kayıt yeni kopya üretmez
            self.assertEqual(self.reg(resources=srcs)["copied"], ["notlar-2.md", "notlar-3.md"])
            self.assertEqual({n: open(os.path.join(kay, n)).read() for n in os.listdir(kay)}, want)
        target = os.path.join(self.dir.name, "hedef.md")
        with open(target, "w") as f:
            f.write("DOKUNMA")
        os.remove(os.path.join(kay, "notlar.md"))
        os.symlink(target, os.path.join(kay, "notlar.md"))
        self.assertEqual(self.reg(resources=srcs[:1])["copied"], [])
        self.assertEqual(open(target).read(), "DOKUNMA")
        self.assertIn(srcs[0], self.doc("GOAL.md"))

    def test_new_project_defaults_are_unchanged(self):
        self.assertTrue(ws.http_register({"name": "yeni", "cwd": os.path.join(self.dir.name, "yeni"), "actor": "brain"})["ok"])
        p = sw.load_projects()["yeni"]
        self.assertEqual((p.phase, p.kind, p.goal), ("planning", "", ""))


class RegisterExistingRemoteTest(_Destructive):
    def test_remote_adoption_keeps_phase_and_goal(self):
        self.act()
        self.fake.set(HOST, [_row("oiso", registered=True)])
        sw.upsert_project("oiso", phase="paused", goal="ESKI", kind="software")
        r = ws.http_register({"name": "oiso", "host": HOST})
        self.assertTrue(r["ok"], r)
        p = sw.load_projects()["oiso"]
        self.assertEqual((p.phase, p.goal, p.kind), ("paused", "ESKI", "software"))
        sw.upsert_project("oiso", phase="planned")
        self.assertFalse(ws.http_register({"name": "oiso", "phase": "done", "actor": "brain"})["ok"])
        self.assertEqual(sw.load_projects()["oiso"].phase, "planned")

    def test_brain_cannot_move_a_local_project_to_a_host(self):
        self.act()
        sw.upsert_project("yrl", phase="planned")
        self.fake.set(HOST, [_row("yrl", registered=True, running=False)])
        r = ws.http_register({"name": "yrl", "host": HOST, "actor": "brain"})
        self.assertFalse(r["ok"])
        self.assertEqual(sw.load_projects()["yrl"].host, "")


class PanicBrainTest(_Local):
    """P3-04: PANIC açıkken beynin devir/durdurma/kayıt/iş çağrısı uygulanmaz; insanınki uygulanır."""

    def setUp(self):
        super().setUp()
        self.fleet = {"ncs": {"cwd": self.cwd}}
        tok = os.path.join(self.dir.name, "tok")
        with open(tok, "w") as f:
            f.write("t")
        os.chmod(tok, 0o600)
        sj.add_service("varaka", "http://127.0.0.1:9", tok)
        sw.upsert_project("bitti", phase="done")
        sw.set_panic(True, "t")

    def test_brain_calls_are_dry(self):
        new = os.path.join(self.dir.name, "yeni")
        with mock.patch.object(sj, "submit_job", side_effect=AssertionError("servise gidilmemeli")):
            for fn, body in ((ws.http_handover, {"name": "ncs"}), (ws.http_stop, {"name": "bitti"}),
                             (ws.http_register, {"name": "yeni", "cwd": new}),
                             (ws.http_job_submit, {"project": "ncs", "kind": "embed"})):
                r = fn(dict(body, actor="brain"))
                self.assertTrue(r.get("dry"), (fn.__name__, r))
                self.assertIn("PANIC", r["note"])
        self.assertEqual([a for a in self.acts if a[0] != "fleet_status"], [])
        self.assertFalse(os.path.exists(new))
        self.assertEqual(sw.load_state().get("ho_pending"), None)

    def test_human_is_not_blocked_and_off_restores_the_brain(self):
        self.assertTrue(ws.http_handover({"name": "ncs"})["ok"])
        sw.set_panic(False, "")
        self.assertNotIn("dry", ws.http_handover({"name": "ncs", "actor": "brain"}))
        self.assertEqual([a[0] for a in self.acts if a[0] != "fleet_status"], ["handover", "handover"])


class BrainRemoteStopTest(_Destructive):
    """P3-05: beyin uzak projeyi yereldeki kurallarla kapatır: işi varsa hiç, done/paused ise önce devir."""

    def stop(self):
        return ws.http_post("/api/steward/stop", {"name": "oiso", "actor": "brain"})

    def test_project_with_work_is_refused(self):
        self.act()
        self.fake.set(HOST, [_row("oiso")])
        r = self.stop()
        self.assertFalse(r["ok"], r)
        self.assertIn("işi var", r["error"])
        self.assertEqual(self.posts(), [])

    def test_done_project_gets_a_handover_then_the_engine_closes_it(self):
        self.act()
        self.fake.set(HOST, [_row("oiso20261017", blueprint="oiso")])
        sw.upsert_project("oiso", phase="done")
        r = self.stop()
        self.assertTrue(r["ok"], r)
        self.assertEqual(self.paths_posted(), ["/api/handover"])
        st = sw.load_state()
        self.assertEqual((list(st["ho_pending"]), st["ho_close"]), (["oiso20261017"], {"oiso20261017": "oiso"}))
        self.fake.facts["oiso20261017"] = _facts("not yazildi\n## READY FOR HANDOVER")
        ws.tick_once("manual")
        self.assertEqual(self.paths_posted(), ["/api/handover", "/api/stop"])

    def test_failed_handover_leaves_no_trace_and_does_not_stop(self):
        self.act()
        self.fake.set(HOST, [_row("oiso")])
        sw.upsert_project("oiso", phase="done")
        self.fake.responses["/api/handover"] = [({"ok": False, "error": "question_open", "code": "question_open"}, 200)]
        self.assertFalse(self.stop()["ok"])
        self.assertEqual(self.paths_posted(), ["/api/handover"])
        self.assertFalse(sw.load_state().get("ho_close"))

    def test_waiting_session_is_untouched(self):
        self.act()
        self.fake.set(HOST, [_row("oiso", waiting_for="permission")])
        sw.upsert_project("oiso", phase="done")
        self.assertEqual(self.stop().get("code"), "waiting_for")
        self.assertEqual(self.posts(), [])


class IdeaExportFilesTest(_Local):
    """P3-06: fikir aktarımı symlink belgeyi kopyayla değiştirmez; UTF-8 olmayan dosya aktarımı yarıda bırakmaz."""

    def setUp(self):
        super().setUp()
        self.fleet = {"ncs": {"cwd": self.cwd}}
        self.idea = sw.add_idea("yeni fikir", project="ncs")

    def export(self):
        return ws.http_idea_export({"id": self.idea.id, "kind": "todo"})

    def worktree(self):
        """`ncs` = bir ana checkout'un worktree'si."""
        main, wt = os.path.join(self.dir.name, "main"), os.path.join(self.dir.name, "wt")
        git = lambda *a: subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *a], check=True,     # noqa: E731
                                        capture_output=True)
        git("init", "-q", main)
        git("-C", main, "commit", "-q", "--allow-empty", "-m", "i")
        git("-C", main, "worktree", "add", "-q", "-b", "wtb", wt)
        with open(os.path.join(main, "TODO.md"), "w", encoding="utf-8") as f:
            f.write("- [ ] eski\n")
        self.fleet["ncs"]["cwd"] = self.cwd = wt
        return main

    def main_text(self, main):
        with open(os.path.join(main, "TODO.md"), encoding="utf-8") as f:
            return f.read()

    def test_symlinked_todo_is_written_through_the_link(self):
        main = self.worktree()
        link = os.path.join(self.cwd, "TODO.md")
        os.symlink(os.path.join(main, "TODO.md"), link)
        self.assertEqual(self.export()["written"], ["ncs"])
        self.assertTrue(os.path.islink(link))
        self.assertIn("yeni fikir", self.main_text(main))

    def test_worktree_without_a_link_uses_the_main_document(self):
        main = self.worktree()
        self.assertEqual(self.export()["written"], ["ncs"])
        self.assertFalse(os.path.lexists(os.path.join(self.cwd, "TODO.md")))
        self.assertIn("yeni fikir", self.main_text(main))

    def test_link_out_of_the_project_is_not_written(self):
        out = os.path.join(self.dir.name, "baska.md")
        with open(out, "w", encoding="utf-8") as f:
            f.write("x\n")
        os.symlink(out, os.path.join(self.cwd, "TODO.md"))
        r = self.export()
        self.assertEqual((r["ok"], r["skipped"]), (False, ["ncs"]))
        self.assertTrue(os.path.islink(os.path.join(self.cwd, "TODO.md")))
        self.assertEqual(sw.load_ideas()[0].status, "new")

    def test_non_utf8_bytes_survive(self):
        self.doc("TODO.md", b"- [ ] \xe7ay\n", "wb")
        self.assertTrue(self.export()["ok"])
        with open(os.path.join(self.cwd, "TODO.md"), "rb") as f:
            raw = f.read()
        self.assertTrue(raw.startswith(b"- [ ] \xe7ay\n"), raw)
        self.assertIn(b"yeni fikir", raw)

    def test_missing_todo_is_still_created(self):
        self.assertTrue(self.export()["ok"])
        self.assertIn("yeni fikir", self.doc("TODO.md"))


class ChangedAnswerTest(_Local):
    """P3-07: sahip cevabını değiştirince proje dosyalarında yeni karar görünür."""

    A, B = "A dergisine gönderelim, bugün hazırla", "Vazgeçtim, B dergisine gönderelim"

    def ask(self):
        self.doc("TOBEDECIDED.md", "## #7 Dergi\nhangisi?\n\n## #8 Baska\n")
        self.doc("TODO.md", "- [ ] is\n")
        return sw.add_question("ncs", "TBD#7 hangi dergi?", source="ncs")

    def answer(self, q, text):
        return ws.http_answer({"id": q.id, "answer": text})["persisted"]

    def test_both_files_show_the_new_answer(self):
        q = self.ask()
        self.answer(q, self.A)
        self.assertEqual(self.answer(q, self.B), {"tbd": "written", "todo": "written"})
        tbd = self.doc("TOBEDECIDED.md").split("\n")
        old, new = (next(i for i, ln in enumerate(tbd) if t in ln) for t in (self.A, self.B))
        self.assertEqual(new, old + 1)
        self.assertIn("güncellendi", tbd[new])
        self.assertLess(new, tbd.index("## #8 Baska"))
        todo = self.doc("TODO.md")
        self.assertEqual((todo.count(q.id), self.A in todo, self.B in todo), (1, False, True))
        self.assertEqual(self.answer(q, self.B), {"tbd": "already", "todo": "already"})      # aynı cevap yinelenmez
        self.assertEqual(self.doc("TOBEDECIDED.md").split("\n"), tbd)

    def test_short_new_answer_updates_the_old_todo_line(self):
        q = self.ask()
        self.answer(q, self.A)
        self.answer(q, "B olsun")
        self.assertNotIn(self.A, self.doc("TODO.md"))
        self.assertIn("B olsun", self.doc("TODO.md"))

    def test_repeated_short_answer_does_not_touch_the_todo(self):
        q = self.ask()
        self.answer(q, "B olsun")
        self.assertEqual(self.answer(q, "B olsun"), {"tbd": "already", "todo": "skipped"})

    def test_short_answer_alone_still_opens_no_todo(self):
        q = self.ask()
        self.answer(q, "B olsun")
        self.answer(q, "A olsun")
        self.assertNotIn(q.id, self.doc("TODO.md"))

    def test_a_note_added_by_the_session_is_not_a_new_answer(self):
        todo = "- [x] (sahip cevabı q1, 2026-12-01) eski is (YAPILDI abc1234)\n"
        self.assertIsNone(sw.todo_insert_answer(todo, "q1", "eski is", "2026-12-22"))
        tbd = "- Sahip cevabı (2026-12-01, değnekçi) [q1] (soru: x): eski is ✅\n"
        self.assertIsNone(sw.tbd_insert_answer(tbd, "q1", "x", "eski is", "2026-12-22"))
        self.assertIsNotNone(sw.tbd_insert_answer(tbd, "q1", "x", "eski", "2026-12-22"))

    def test_closed_todo_line_is_kept_and_a_new_one_opens(self):
        new = sw.todo_insert_answer("- [x] (sahip cevabı q1, 2026-12-01) eski is\n", "q1", "yeni is", "2026-12-22")
        self.assertEqual(new, "- [x] (sahip cevabı q1, 2026-12-01) eski is\n- [ ] (sahip cevabı q1, 2026-12-22) yeni is\n")


class PersistWriteErrorTest(_Local):
    """P3-08: yerel yazım hatası sessiz kalmaz, yeniden denenir; UTF-8 olmayan baytlar bozulmaz."""

    TEXT = "bunu şöyle yap lütfen, sonra bana söyle"

    def full_disk(self, *names):
        """`atomic_write_text`: adı `names`te olan (boş = her) belgeye yazım ENOSPC."""
        real = atomic_json.atomic_write_text

        def write(path, *a, **k):
            if not names or os.path.basename(path) in names:
                raise OSError(28, "ENOSPC")
            return real(path, *a, **k)
        return mock.patch.object(atomic_json, "atomic_write_text", write)

    def answer(self):
        q = sw.add_question("ncs", "ne yapalim?", source="ncs")
        self.notes.clear()
        return q, ws.http_answer({"id": q.id, "answer": self.TEXT})["persisted"]

    def test_tbd_failure_still_writes_todo_and_is_queued(self):
        with self.full_disk("TOBEDECIDED.md"):
            q, out = self.answer()
        self.assertEqual(out, {"tbd": "failed", "todo": "written", "retry": "queued"})
        self.assertIn(q.id, self.doc("TODO.md"))
        ws._persist_retry_step("default", now=time.time() + 120)            # disk açıldı
        self.assertIn(self.TEXT, self.doc("TOBEDECIDED.md"))
        self.assertEqual(sw.load_state().get("persist_retry"), {})
        self.assertEqual(self.doc("TODO.md").count(q.id), 1)

    def test_owner_is_told_when_it_keeps_failing(self):
        with self.full_disk():
            self.answer()
            ws._persist_retry_step("default", now=time.time() + ws.PERSIST_NOTIFY_SECONDS + 60)
        self.assertEqual(len(self.notes), 1)
        self.assertIn("YAZILAMADI", self.notes[0])

    def test_owner_is_told_at_once_when_the_queue_cannot_be_written_either(self):
        with self.full_disk(), \
                mock.patch.object(ws, "_persist_queue", side_effect=OSError(28, "ENOSPC")):
            _q, out = self.answer()
        self.assertNotIn("retry", out)
        self.assertEqual(len(self.notes), 1)

    def test_undelivered_answer_write_failure_is_reported(self):
        q = sw.add_question("ncs", "ne yapalim?", source="ncs")
        q = sw.answer_question(q.id, self.TEXT)
        with self.full_disk():
            self.assertEqual(ws._preserve_undelivered_answer(q, ws.steward_config(), None, sw.load_projects()), "failed")
        self.assertIn("dosya yazılamadı", self.notes[-1])

    def test_non_utf8_bytes_are_kept(self):
        for name in ("TOBEDECIDED.md", "TODO.md"):
            self.doc(name, b"- \xe7ay\n", "wb")
        q, out = self.answer()
        self.assertEqual(out, {"tbd": "written", "todo": "written"})
        for name in ("TOBEDECIDED.md", "TODO.md"):
            with open(os.path.join(self.cwd, name), "rb") as f:
                self.assertTrue(f.read().startswith(b"- \xe7ay\n"), name)

    def test_link_out_of_the_project_is_not_replaced(self):
        out = os.path.join(self.dir.name, "baska.md")
        with open(out, "w", encoding="utf-8") as f:
            f.write("x\n")
        link = os.path.join(self.cwd, "TOBEDECIDED.md")
        os.symlink(out, link)
        _q, res = self.answer()
        self.assertEqual(res["tbd"], "failed")
        self.assertTrue(os.path.islink(link))


class SameDirectiveIdTest(_Local):
    """P3-10: aynı `_did` ile bekleyen yeniden deneme direktifi ikinci kez göndermez."""

    def test_retry_waiting_on_the_lock_is_a_duplicate(self):
        sent, seen = [], []
        lock = ws._ctx("default").lock

        class Lock:
            """Kilit tam bırakıldığı anda (ilk istek dönmeden) sıradaki istek girer: yarışın kesin hali."""
            depth = 0

            def __enter__(s):
                lock.acquire()
                s.depth += 1

            def __exit__(s, *a):
                s.depth -= 1
                lock.release()
                if not s.depth and not seen:
                    seen.append(None)
                    seen[0] = ws.http_directive(dict(body))
        body = {"name": "ncs", "text": "yap", "_did": "0123456789ab"}
        self.addCleanup(ws._DID_DONE.clear)
        with mock.patch.object(ws, "_give_directive", lambda p, text, **k: sent.append(text) or {"ok": True, "name": "ncs"}), \
                mock.patch.object(ws._ctx("default"), "lock", Lock()):
            self.assertTrue(ws.http_directive(dict(body))["ok"])
        self.assertEqual(sent, ["yap"])
        self.assertTrue(seen[0].get("duplicate"), seen)


class AutoReviewVerifyTest(_Local):
    """P3-09: zamanlayıcının review doğrulaması insan direktifi sayılmaz; paused proje yeniden açılmaz."""

    def setUp(self):
        super().setUp()
        settings.save_settings({"stewards": {"rev": {"role": "reviewer", "review_auto_verify": "on"}}})
        self.sent = []
        view = sw.SessionView(name="ncs", running=True, cwd=self.cwd, cli="claude", busy=False, history_size=1, tmux=True,
                              started_at=1.0, last_activity=1.0)
        for p in (mock.patch.object(ws, "_owner_project_views", lambda n: ("default", [view], None)),
                  mock.patch.object(ws.rv, "load_findings", lambda p: {"f1": {"id": "f1", "state": "new", "project": "ncs"}}),
                  mock.patch.object(ws.rv, "pool_enabled", lambda pool: ["ncs"]),
                  mock.patch.object(ws.web_review, "verify_candidates", lambda *a: [{"id": "f1"}]),
                  mock.patch.object(ws.rv, "build_verify_message", lambda *a: "STEWARD-REVIEW dogrula"),
                  mock.patch.object(ws.rv, "mark_verify_sent", lambda *a: ["f1"]),
                  mock.patch.object(ws, "_give_directive", lambda p, text, **k: self.sent.append(k["actor"]) or {"ok": True})):
            p.start()
            self.addCleanup(p.stop)

    def auto(self):
        return ws.auto_review_verify(ws.steward_config("rev"))

    def test_active_project_is_verified_as_the_engine(self):
        self.assertEqual(self.auto(), {"project": "ncs", "findings": ["f1"]})
        self.assertEqual(self.sent, ["engine"])

    def test_paused_project_panic_and_drain_hold_it(self):
        sw.upsert_project("ncs", phase="paused")
        self.assertIsNone(self.auto())
        self.assertEqual(sw.load_projects()["ncs"].phase, "paused")
        sw.upsert_project("ncs", phase="planned")
        sw.set_panic(True, "t")
        self.assertIsNone(self.auto())
        sw.set_panic(False, "")
        settings.save_settings({"steward": {"enabled": "on", "mode": "act", "drain": "on"}})
        self.assertIsNone(self.auto())
        settings.save_settings({"steward": {"enabled": "on", "mode": "act", "drain": "off"}})
        with mock.patch.object(ws, "quota_blocks_target", lambda *a: True):
            self.assertIsNone(self.auto())
        self.assertEqual(self.sent, [])

    def test_manual_verify_reaches_a_paused_project_without_reopening_it(self):
        sw.upsert_project("ncs", phase="paused")
        self.assertTrue(ws.http_review_verify({"project": "ncs"}, sid="rev")["ok"])
        self.assertEqual((self.sent, sw.load_projects()["ncs"].phase), ([""], "paused"))

    def test_self_mode_is_not_held(self):
        settings.save_settings({"stewards": {"rev": {"role": "reviewer", "review_auto_verify": "on", "review_verify_mode": "self"}}})
        sw.upsert_project("ncs", phase="paused")
        with mock.patch.object(ws.web_review, "self_verify", lambda *a: {"ok": True, "findings": ["f1"]}):
            self.assertEqual(self.auto(), {"project": "ncs", "findings": ["f1"]})


class IdentityRemoveDbTest(_Local):
    """P3-11: silinen kimliğin DB satırları da gider; aynı adla yaratılan kimlik boş açılır."""

    def setUp(self):
        super().setUp()
        self.db = store.Store(os.path.join(self.dir.name, "t.db"))
        self.addCleanup(self.db.close)
        for p in (mock.patch.dict(os.environ, {"CLAUDEOPS_STORE_BACKEND": "db"}),
                  mock.patch("claudeops.paths.CLAUDEOPS_DIR", self.dir.name),
                  mock.patch.object(store, "default_store", lambda: self.db)):
            p.start()
            self.addCleanup(p.stop)

    def fill(self):
        self.assertTrue(ws.http_identity_create({"target": "abc"})["ok"])
        sw.add_question("", "eski soru", source="t", paths="abc")
        sw.save_state({"ho_pending": {"x": 1.0}}, "abc")
        sw.add_idea("eski fikir", paths="abc")
        self.assertTrue(self.db.list_docs("steward/stewards/abc/"))
        sw.save_state({"k": 1})                                                      # default kimlik: dokunulmaz
        self.db.set_doc("steward/stewards/abc/state", {"ho_pending": {"x": 2.0}})    # ayna bayat: doğruluk DB'de

    def check_recreated_empty(self, dest):
        with open(os.path.join(dest, "state.json"), encoding="utf-8") as f:
            self.assertEqual(json.load(f), {"ho_pending": {"x": 2.0}})               # veri taşınan dizinde duruyor
        self.assertEqual(self.db.list_docs("steward/stewards/abc/"), [])
        self.assertTrue(ws.http_identity_create({"target": "abc"})["ok"])
        self.assertEqual((sw.load_questions("abc"), sw.load_ideas("abc"), sw.load_state("abc")), ([], [], {}))
        self.assertEqual(sw.load_state(), {"k": 1})

    def test_panel_remove(self):
        self.fill()
        held, real, lock = [], settings.save_settings, os.path.join(sw.STEWARD_DIR, ".ownership.lock")

        def save(patch):
            held.append(sw._HELD.held.get(lock, 0))
            return real(patch)
        with mock.patch.object(settings, "save_settings", save):
            r = ws.http_identity_remove({"target": "abc"})
        self.assertTrue(r["ok"], r)
        self.assertEqual(held, [1])                                               # ayar kaydı sahiplik kilidi İÇİNDE silinir
        self.check_recreated_empty(r["dir"])

    def test_cli_remove(self):
        self.fill()
        with mock.patch.object(cli, "_project_running", lambda n: False), mock.patch("builtins.print"):
            self.assertEqual(cli.cmd_remove(types.SimpleNamespace(target_sid="abc")), 0)
        removed = os.path.join(sw.STEWARD_DIR, "stewards", ".removed")
        self.check_recreated_empty(os.path.join(removed, os.listdir(removed)[0]))


class TransferTest(_Destructive):
    """P3-12: proje devri uzak oturumu görür, bekleyen izleri projeyle taşır."""

    def setUp(self):
        super().setUp()
        settings.save_settings({"stewards": {"abc": {}}})
        self.act()

    def move(self, **kw):
        return ws.http_identity_transfer(dict({"project": "oiso", "to": "abc"}, **kw))

    def test_running_or_unknown_remote_session_refuses(self):
        self.fake.set(HOST, [_row("oiso20261017", blueprint="oiso")])
        self.assertIn("running on", self.move()["error"])
        self.fake.set(HOST, [_row("oiso", running=False)], ok=False)
        self.assertIn("unknown", self.move()["error"])
        self.assertEqual(sw.project_owner("oiso"), "default")
        self.fake.set(HOST, [_row("oiso", running=False)])
        self.assertTrue(self.move()["ok"])
        self.assertEqual(sw.project_owner("oiso"), "abc")

    def test_force_and_cli(self):
        self.fake.set(HOST, [_row("oiso")])
        args = types.SimpleNamespace(project="oiso", to="abc", target="", force=False)
        with mock.patch.object(cli, "_project_running", lambda n: False), mock.patch("builtins.print"):
            self.assertEqual(cli.cmd_transfer(args), 1)
            self.assertEqual(sw.project_owner("oiso"), "default")
        self.assertTrue(self.move(force=True)["ok"])

    def test_pending_traces_move_with_the_project(self):
        sw.upsert_project("kalan", phase="planned")
        q = sw.add_question("oiso", "ne yapalim?", source="oiso")
        sw.answer_question(q.id, "bunu boyle yap lutfen", by="owner_panel")
        kq = sw.add_question("kalan", "ya bu?", source="kalan")
        retry, other = {"first": 1.0, "next": 1.0, "tries": 1}, {"first": 2.0, "next": 2.0, "tries": 0}
        sw.save_state({"persist_retry": {q.id: retry, kq.id: other},
                       "held_directives": {"oiso": [{"text": "yap", "at": 1.0}], "kalan": [{"text": "k", "at": 1.0}]},
                       "owned": {"oiso": "", "kalan": "kalan"},
                       "ho_pending": {"oiso20261017": 5.0, "kalan": 6.0}, "ho_close": {"oiso20261017": "oiso"}})
        sw.save_state({"held_directives": {"baska": []}, "x": 1}, "abc")
        sw.transfer_project("oiso", "abc")
        self.assertEqual(sw.load_state("abc"), {
            "held_directives": {"baska": [], "oiso": [{"text": "yap", "at": 1.0}]}, "x": 1, "persist_retry": {q.id: retry},
            "owned": {"oiso": ""}, "ho_pending": {"oiso20261017": 5.0}, "ho_close": {"oiso20261017": "oiso"}})
        self.assertEqual(sw.load_state(), {
            "persist_retry": {kq.id: other}, "held_directives": {"kalan": [{"text": "k", "at": 1.0}]},
            "owned": {"kalan": "kalan"}, "ho_pending": {"kalan": 6.0}, "ho_close": {}})


class QuestionKeyTest(_Local):
    """P3-13: soru cevaplama anahtarı beynin yanıtlarına girmez."""

    def setUp(self):
        super().setUp()
        with open(ws.TUNNEL_URL_FILE, "w", encoding="utf-8") as f:
            f.write("https://tun.example.com")

    def test_ask_and_answer_replies_have_no_key(self):
        q = sw.add_question("ncs", "A mi B mi?", source="ncs")
        sent = []
        with mock.patch.object(mcp_steward, "_api", lambda port, m, path, body: sent.append(body) or ws.http_post(path, body)):
            for text in ("A mi B mi?", "yeni soru?"):
                r = mcp_steward._ask(1, {"project": "ncs", "question": text})
                self.assertTrue(r["ok"], r)
                self.assertNotIn("link", r)
        self.assertIn("/q/", ws.http_ask({"project": "ncs", "text": "A mi B mi?"})["link"])      # insan çağrısı aynen
        r = ws.http_answer({"id": q.id, "answer": "A"})
        self.assertNotIn("key", r["question"])
        rq = sw.add_question("ncs", "sira?", source="ncs", routine=True)
        self.assertNotIn(rq.key, json.dumps(ws.http_answer({"id": rq.id, "answer": "once a", "actor": "brain"})))


class ResourceBlockTest(unittest.TestCase):
    """P3-14: bilinen kimlik dosyaları ve sistem dosyaları `kaynaklar/`a kopyalanmaz."""

    def test_home_dotfiles_and_system_files(self):
        home = os.path.expanduser("~")
        for p in (".claude.json", ".npmrc", ".pypirc", ".config/rclone/rclone.conf", ".config/gcloud/x.db", ".bash_history",
                  ".ssh/config", ".local/share/keyrings/x"):
            self.assertTrue(ws._resource_blocked(os.path.join(home, p)), p)
        for p in ("/proc/self/environ", "/sys/kernel/x", "/dev/shm/x", "/tmp/x/.npmrc"):
            self.assertTrue(ws._resource_blocked(p), p)
        for p in (os.path.join(home, "Downloads/makale.pdf"), os.path.join(home, "work/.gizli/not.md"), "/tmp/x/proc/a.txt", "/devnot.md"):
            self.assertFalse(ws._resource_blocked(p), p)


class JobKindsPartialTest(_Local):
    """P3-15: bir servisin kataloğu okunamadıysa ona ait olabilecek iş türü "geçersiz" sayılmaz."""

    def gate(self, second):
        ws._JOB_KINDS_CACHE.clear()
        self.addCleanup(ws._JOB_KINDS_CACHE.clear)

        def request(svc, *a, **k):
            if svc["url"] == "b" and second is None:
                raise OSError("down")
            return 200, {"kinds": ["embed"] if svc["url"] == "a" else second}
        with mock.patch.object(sj, "load_services", lambda: {"a": {"url": "a"}, "b": {"url": "b"}}), \
                mock.patch.object(sj, "request_json", request):
            act = sw.Action("ask", "ncs", "", {"text": sw.JOB_REQUEST_PREFIX + "render x.txt", "project": "ncs"})
            return ws._job_marker_gate(act, ws.steward_config(), "ncs", "", None)

    def test_unreadable_catalogue_lets_the_request_through(self):
        self.assertIsNone(self.gate(None))

    def test_all_catalogues_read_still_rejects_an_unknown_kind(self):
        self.assertEqual(self.gate(["noop"])["skipped"], "job_marker_unknown_kind")
        self.assertIsNone(self.gate(["render"]))


if __name__ == "__main__":
    unittest.main()
