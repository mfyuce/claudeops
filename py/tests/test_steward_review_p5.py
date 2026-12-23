"""rsstew incelemesi 22 Ara 2026, Parça 5 (küçük modüller) düzeltmelerinin testleri. Canlı tmux/CLI/ağ YOK.
Çalıştırma: python3 -m unittest discover -s py/tests"""
import datetime
import os
import subprocess
import sys
import time
import unittest
from unittest import mock
from zoneinfo import ZoneInfo

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from steward_testlib import _Tmp  # noqa: E402
from claudeops import routing, steward as sw, steward_advance as sa, steward_ask, steward_jobs as sj, steward_nowork as snw, steward_quota as sq  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402


class OwnerOnlyTest(unittest.TestCase):
    """P5-08: kesin silme, git geçmişi yazma ve şifre sahibindir; genel "kaldır/temizle" (sahip kararı bekliyor) değişmedi."""

    def _brain(self, text):
        return sw.brain_may_answer(sw.Question(id="q", project="p", text=text, created_at=1.0, routine=True))[0]

    def test_destructive_history_and_password_are_owner_questions(self):
        for t in ("rm -rf build/ çalıştırayım mı?", "sudosuz rm -R eski", "tabloyu truncate edeyim mi?", "DROP TABLE jobs çalışsın mı?",
                  "dosyaları yok edeyim mi?", "eskiler yok edilsin mi?", "commit geçmişini yeniden yazayım mı?", "should I rewrite the git history?",
                  "filter-repo koşayım mı?", "ŞİFRE yazayım mı?", "şifreleri nereye koyayım?"):
            self.assertFalse(self._brain(t), t)

    def test_neighbours_stay_routine(self):
        for t in ("docker run --rm -it ile deneyeyim mi?", "çıktı truncated görünüyor, tekrar edeyim mi?", "farkı yok etkisi az, devam mı?",
                  "şifreleme AES mi olsun?", "şifreli bağlantı testi koşsun mu?", "şifresiz http reddedilsin mi?", "geçmişi okuyayım mı?",
                  "eski klasörü kaldırayım mı?", "önbelleği temizleyeyim mi?"):
            self.assertTrue(self._brain(t), t)


NOW = 1_800_000_000.0


def _idle_view(**kw):
    base = dict(running=True, blueprint="p", cwd="/w", cli="claude", busy=False, tmux=True, started_at=1.0, last_activity=NOW - 2700,
                last_assistant="Hepsi bitti.\nSTEWARD-NEXT: yok")
    base.update(kw)
    return sw.SessionView(name="p", **base)


class UnreadableTodoTest(_Tmp):
    """P5-03: okunamayan TODO.md "iş yok" değildir; proje kapatılmaz. Dosya hiç yoksa kapatma sürer."""

    def _close(self, prepare):
        cwd = os.path.join(self.dir.name, "p")
        os.makedirs(cwd, exist_ok=True)
        prepare(os.path.join(cwd, "TODO.md"))
        projects = {"p": sw.Project(name="p", phase="planned")}
        cfg = sw.Config(enabled=True, mode="act")
        cfg.no_work_close = "act"
        ctx = {"open_q": set(), "answer_pending": {}, "review": {}, "jobs": set(), "errors": []}
        with mock.patch.object(ws, "_cwd_resolver", lambda: (lambda n: cwd)):
            acts, st = snw.plan_no_work_close([_idle_view()], projects, {}, cfg, NOW, [], None, ctx=ctx, open_work=ws._open_work_close_of(projects))
        return [a.kind for a in acts], st["no_work_report"]["p"]["why"]

    @staticmethod
    def _put(text):
        def put(path):
            with open(path, "w", encoding="utf-8") as f:
                f.write(text)
        return put

    def test_only_unreadable_file_blocks_closing(self):
        self.assertEqual(self._close(lambda path: None), (["idle_close"], ""))
        self.assertEqual(self._close(self._put("- [x] bitti\n")), (["idle_close"], ""))
        with mock.patch.object(sa, "TODO_MAX_BYTES", 20):
            self.assertEqual(self._close(self._put("- [ ] iş\n" + "x" * 40)), ([], "no_work:todo_unknown"))

        def broken(path):
            os.unlink(path)
            os.symlink("/yok/TODO.md", path)
        self.assertEqual(self._close(broken), ([], "no_work:todo_unknown"))

    def test_unknown_count_does_not_close(self):
        def boom(_p):
            raise OSError("EIO")
        for ow in (lambda _p: None, boom):
            r = snw.check_session(_idle_view(), sw.Project(name="p", phase="planned"), {}, sw.Config(), NOW, ow, {})
            self.assertEqual((r["close"], r["why"]), (False, "no_work:todo_unknown"))

    def test_todo_over_two_megabytes_is_still_counted(self):
        cwd = os.path.join(self.dir.name, "p")
        os.makedirs(cwd)
        self._put("x" * 2_100_000 + "\n- [ ] iş\n")(os.path.join(cwd, "TODO.md"))
        with mock.patch.object(ws, "_cwd_resolver", lambda: (lambda n: cwd)):
            self.assertEqual(ws._open_work_of({"p": sw.Project(name="p")})("p"), 1)


class BrainRestartRaceTest(_Tmp):
    """P5-02: kilit beklenirken oturuma cevap iletildiyse beynin restart'ı oturumu durdurmaz; durdurduysa direktif reddedilmez."""

    def _restart(self, before_stop=None, on_stop=None):
        sw.upsert_project("p", phase="planned", goal="g")
        ops, live = [], [mock.Mock(cwd="/w", sid="s", cli="claude")]
        live[0].name = "p"

        def act(kind, *a, **k):
            if kind == "status_payload":
                return {"sessions": [{"name": "p", "running": bool(live), "busy": False}]}
            if kind == "stop":
                ops.append("stop")
                live.clear()
                if on_stop:
                    on_stop()
                return {"ok": True}
            return {}

        def give(*a, **k):
            ops.append("directive")
            return {"ok": True, "name": "p"}
        with mock.patch.object(ws, "_act", act), mock.patch.object(ws, "_live_sessions", lambda *a: list(live)), \
                mock.patch.object(ws, "_gate", lambda *a, **k: None), \
                mock.patch.object(ws, "_give_directive", give), mock.patch.object(ws, "_todo_record_directive", lambda *a: "skipped:system"), \
                mock.patch.object(ws, "subagent_active_for", lambda *a, **k: False), mock.patch.object(ws, "_name_host", lambda n: ""), \
                mock.patch.object(ws, "_restart_dialog_refusal", lambda *a: before_stop() if before_stop else None):
            return ws.http_restart({"name": "p", "text": "sürdür", "actor": "brain", "reason": "takıldı"}), ops

    @staticmethod
    def _answer_delivered():
        with sw.steward_lock():
            st = sw.load_state()
            st["last_directive_at"] = {"p": time.time()}
            sw.save_state(st)

    def test_answer_delivered_while_waiting_for_the_lock(self):
        res, ops = self._restart(before_stop=self._answer_delivered)
        self.assertEqual((res["ok"], res.get("code"), ops), (False, "session_busy", []))

    def test_directive_is_not_refused_after_the_stop(self):
        res, ops = self._restart(on_stop=self._answer_delivered)
        self.assertEqual((res["ok"], ops), (True, ["stop", "directive"]))

    def test_request_body_cannot_skip_the_check(self):
        self._answer_delivered()
        with mock.patch.object(ws, "_act", lambda *a, **k: {}), mock.patch.object(ws, "_live_sessions", lambda *a: []), \
                mock.patch.object(ws, "_gate", lambda *a, **k: None), \
                mock.patch.object(ws, "_give_directive") as give:
            res = ws.http_directive({"name": "p", "text": "x", "actor": "brain", "_checked": True})
        self.assertEqual((res["ok"], give.called), (False, False))


class DoneWithOpenQuestionTest(unittest.TestCase):
    """P5-05: sahibe açık soru varken proje hiçbir yolda `done` olmaz, `paused` olur."""
    OK = "STEWARD-DONE-CONFIRMED: abc1234 kalan açık iş 0, kanıt"

    def _tick(self, text, state=None, questions=(), sub=False, work=0, now=5000.0):
        v = sw.SessionView(name="p", running=True, blueprint="p", busy=False, last_activity=1000.0, started_at=500.0, last_assistant=text,
                           subagent_active=sub)
        acts, st = sw.plan_tick([v], {"p": sw.Project(name="p", phase="planned")}, state or {}, sw.Config(enabled=True, mode="act"), now,
                                list(questions), [], open_work=lambda _p: work)
        return [a.payload.get("phase") for a in acts if a.kind == "set_phase"], [a.name for a in acts if a.kind in ("handover", "stop")], st

    def test_question_in_the_same_reply(self):
        self.assertEqual(self._tick("STEWARD-ASK: Hangi dergiye gönderelim?\n" + self.OK)[:2], (["paused"], ["p"]))
        self.assertEqual(self._tick("STEWARD-ROUTINE: Testi koşayım mı?\n" + self.OK)[0], ["done"])

    def test_deferred_confirmation(self):
        q = sw.Question(id="q1", project="p", text="Hangi dergi?", created_at=1.0)
        _, _, st = self._tick(self.OK, sub=True)
        self.assertEqual(self._tick(self.OK, st, now=5200.0)[0], ["done"])
        self.assertEqual(self._tick(self.OK, st, [q], now=5200.0)[:2], (["paused"], ["p"]))

    def test_owner_said_finished_then_deferred(self):
        for answer, phases in (("bitti", ["done"]), ("devam", [])):
            q = sw.Question(id="q1", project="p", text="p: STEWARD-DONE-CONFIRMED geldi ... Gerçekten bitti mi?", created_at=4000.0,
                            status="answered", answer=answer, answered_at=4500.0, delivered_at=4600.0)
            st = {"done_pending": {"p": "p"}}
            got, _, st = self._tick("x", st, [q], work=3, now=5200.0)
            self.assertEqual((got, st.get("done_pending") or {}), (phases, {}), answer)


class WorktreeTodoTest(_Tmp):
    """P5-07: bulgu worktree'nin belge bağı izlenerek ana checkout'a yazıldı; ilerletme satırı orada bulur."""

    def test_line_in_the_main_checkout_is_found(self):
        main, wt, other = (os.path.join(self.dir.name, n) for n in ("ana", "wt", "baska"))
        git = lambda *a: subprocess.run(["git", "-C", main, "-c", "user.name=t", "-c", "user.email=t@t", *a], check=True, capture_output=True)   # noqa: E731
        os.makedirs(main)
        os.makedirs(other)
        git("init", "-q")
        git("commit", "-q", "--allow-empty", "-m", "x")
        git("worktree", "add", "-q", wt)
        for d in (main, other):
            with open(os.path.join(d, "TODO.md"), "w", encoding="utf-8") as f:
                f.write("- [ ] (review p:a:R-1) düzelt\n")
        os.symlink(os.path.join(main, "TODO.md"), os.path.join(wt, "TODO.md"))
        rec = {"p:a:R-1": {"project": "p", "state": "exported", "title": "t", "where": "a.py", "severity": "P2"}}
        for path, want in ((os.path.join(main, "TODO.md"), "open"), (os.path.join(wt, "TODO.md"), "open"), (os.path.join(other, "TODO.md"), "missing")):
            rec["p:a:R-1"]["exported_to"] = path
            self.assertEqual([c["todo"] for c in sa.candidates([rec], lambda n: wt)], [want], path)
        self.assertEqual(sa.todo_status(os.path.join(main, "TODO.md"), other, "p:a:R-1"), "missing")


class ResetDayPrefixTest(unittest.TestCase):
    """P5-06: `/usage`in "day N of 7" ekli yeni biçiminde de sıfırlanma zamanı ve günlük tavan çözülür."""

    def test_new_and_old_formats_agree(self):
        now = datetime.datetime(2026, 12, 22, 21, 0, tzinfo=ZoneInfo("Europe/Istanbul")).timestamp()
        want = datetime.datetime(2026, 12, 28, 18, 0, tzinfo=ZoneInfo("Europe/Istanbul")).timestamp()
        old = "Resets Dec 28, 6pm (Europe/Istanbul)"
        cfg = {"mode": "auto", "final_limit": "99"}
        for detail in (old, "Resets day 2 of 7 · resets Dec 28, 6pm (Europe/Istanbul)", "Resets day 2 of 7 · Resets Dec 28, 6pm (Europe/Istanbul)"):
            u = sq.usage_from_entries([{"label": "Current week (all models)", "percent": "60", "detail": detail}], now)
            self.assertEqual((u.week_pct, u.reset_ts), (60.0, want), detail)
            self.assertEqual(sq.decide(cfg, u, now).action, "drain", detail)
        for tail in (" · resets Dec 28, 6pm (Europe/Istanbul)", " · day 2 of 7 · resets Dec 28, 6pm (Europe/Istanbul)"):
            self.assertEqual(sq.parse_usage("Current week (all models): 60% used" + tail, now).reset_ts, want, tail)
        u = sq.parse_usage("Current week (all models): 60% used\nCurrent week (Fable): 1% used · resets Dec 28, 6pm (Europe/Istanbul)", now)
        self.assertIsNone(u.reset_ts)


class SlotPressureTest(unittest.TestCase):
    """P5-04: slot baskısı yalnız yer açılınca başlatma olacaksa ve arka plan işi olmayan oturumu durdurur."""

    def _stops(self, **kw):
        kw = dict(dict(auto_start=True, drain=False), **kw)
        cfg = sw.Config(enabled=True, mode="act", max_active=3)
        for k, v in kw.items():
            setattr(cfg, k, v)
        projects = {n: sw.Project(name=n, phase="planned", cadence_minutes=30) for n in ("a", "b", "c", "bekleyen")}
        views = [sw.SessionView(name=n, running=True, blueprint=n, busy=False, last_activity=NOW - 9000, started_at=NOW - 9e4, **x)
                 for n, x in (("a", {}), ("b", {"subagent_active": True}), ("c", {"subagent_unknown": True}))]
        acts, st = sw.plan_tick(views, projects, {}, cfg, NOW, [], [])
        self.assertIn("bekleyen", st["start_blocked"]["projects"])
        return [a.name for a in acts if a.kind == "stop"]

    def test_only_idle_session_without_background_work(self):
        self.assertEqual(self._stops(), ["a"])

    def test_nothing_is_stopped_when_no_start_can_follow(self):
        self.assertEqual(self._stops(auto_start=False), [])
        self.assertEqual(self._stops(drain=True), [])
        self.assertEqual(self._stops(max_starts_per_tick=0), [])


class OpenAnswerFormsTest(unittest.TestCase):
    """P5-09: yalnız emir/istek biçimleri projeyi açar; "başlamadan önce sor" ve "ok ama şimdi değil" açmaz."""

    def test_mentions_and_yes_but_hold_do_not_open(self):
        for t in ("Başlamadan önce bana sor", "başlamayı ertele", "Devamını sonra konuşalım", "Başlangıç maddesini sil, gerisi kalsın",
                  "ok ama şimdi değil", "evet ama şimdi değil", "evet, paused kalsın", "Evet, bekle", "devam etmeden önce sor", "başlatmayı düşünelim"):
            self.assertFalse(sw.is_open_answer(t), t)

    def test_requests_still_open(self):
        for t in ("başla", "Başlat", "başlatılsın", "başlayalım", "başlayabilirsin", "başlar mısın", "Başlayın lütfen", "devam", "devam edelim",
                  "Evet, bekleyen işleri yap", "evet, önce testler bitsin sonra başla", "ok", "ok, Sonnet ile", "evet; paused projeyi aç", "Start with tests"):
            self.assertTrue(sw.is_open_answer(t), t)


class TodoChangeWaitsTest(unittest.TestCase):
    """P5-10: TODO değişimi, o tick'te başlatılamayan projede kaybolmaz."""

    def _tick(self, st, sha, now, **kw):
        cfg = sw.Config(enabled=True, mode="act", max_starts_per_tick=1)
        cfg.auto_start = True
        for k, v in kw.items():
            setattr(cfg, k, v)
        projects = {n: sw.Project(name=n, phase="planned", cadence_minutes=1440, last_visit=NOW - 60) for n in ("a", "b")}
        acts, st = sw.plan_tick([], projects, st, cfg, now, [], [], open_work=lambda _p: 1, todo_sha=lambda n: sha)
        return [a.name for a in acts if a.kind == "start"], dict(st, last_tick=now)

    def test_second_project_starts_on_the_next_tick(self):
        _, st = self._tick({}, "s1", NOW)
        first, st = self._tick(st, "s2", NOW + 30)
        projects_left = {"a", "b"} - set(first)
        self.assertEqual((len(first), st["todo_seen"][first[0]]), (1, "s2"))
        self.assertEqual({n for n, s in st["todo_seen"].items() if s == "s1"}, projects_left)
        self.assertEqual(st["start_blocked"]["projects"], sorted(projects_left))

    def test_drain_keeps_the_trigger(self):
        _, st = self._tick({}, "s1", NOW)
        self.assertEqual(self._tick(st, "s2", NOW + 30, drain=True)[0], [])
        _, st = self._tick(st, "s2", NOW + 30, drain=True)
        self.assertEqual(len(self._tick(st, "s2", NOW + 60)[0]), 1)
        _, st = self._tick(st, "s1", NOW + 60)                       # değişiklik geri alındı: tetik de biter
        self.assertEqual(self._tick(st, "s1", NOW + 90)[0], [])


class PollLimitTest(_Tmp):
    """P5-12: servisi olmayan 20 açık iş, çalışan servisin yoklamasını durdurmaz; sınır denenen işleri sayar."""

    def setUp(self):
        super().setUp()
        self.addCleanup(sj.reset_backoff)
        token = os.path.join(self.dir.name, "t")
        with open(token, "w") as f:
            f.write("x")
        os.chmod(token, 0o600)
        for name, port in (("varaka", 9), ("bozuk", 10)):
            sj.add_service(name, f"http://127.0.0.1:{port}", token)

    def _poll(self, *services):
        sj._save_jobs([sj.new_record(s, i, "p", "noop", "queued", f"k{i}") for i, s in enumerate(services)], sw.paths_for("default"))
        seen = []

        def fetch(svc, path):
            seen.append(path)
            if svc["url"].endswith(":10"):
                raise RuntimeError("beklenmeyen")
            return 200, {"requester": "p", "state": "running"}
        return sj.poll_jobs("default", force=True, fetch=fetch), len(seen)

    def test_dead_service_does_not_use_up_the_limit(self):
        n = sj.POLL_MAX_PER_RUN
        for dead, errors in (("silinmis", 0), ("bozuk", 1)):
            res, seen = self._poll(*[dead] * n, "varaka")
            self.assertEqual((res["polled"], res["errors"], res["skipped"], seen), (1, errors, n - errors, 1 + errors), dead)
        res, seen = self._poll(*["varaka"] * (n + 5))
        self.assertEqual((res["polled"], seen), (n, n))


class ReopenWithoutTodoTest(unittest.TestCase):
    """P5-13: kapanırken TODO.md'si olmayan proje, dosya sonradan yazılınca yeniden açılır."""

    def test_new_todo_reopens(self):
        projects = {"p": sw.Project(name="p", phase="paused")}
        for rec, sha, want in (({"at": 1.0, "sha": ""}, "yeni", ["todo_changed"]), ({"at": 1.0, "sha": ""}, "", []), ({"at": 1.0}, "yeni", []),
                               ({"at": 1.0, "sha": "a"}, "a", [])):
            acts = snw.plan_no_work_reopen(projects, {"no_work_paused": {"p": rec}}, NOW, {}, lambda _n: sha)
            self.assertEqual([a.payload["trigger"] for a in acts], want, (rec, sha))


class DecisionsTailTest(_Tmp):
    """P5-14: uzun `owner_decisions.md`nin SONU (yeni kararlar) tutulur ve kesildiği yazılır."""

    def test_newest_decisions_survive(self):
        os.makedirs(os.path.dirname(steward_ask.decisions_path()), exist_ok=True)

        def section(text, lang="tr"):
            with open(steward_ask.decisions_path(), "w", encoding="utf-8") as f:
                f.write(text)
            return steward_ask.decisions_section(lang)
        lines = [f"- karar {i}: " + "x" * 90 for i in range(200)]
        out = section("\n".join(lines))
        self.assertIn(lines[-1], out)
        self.assertNotIn(lines[0] + "\n", out)
        self.assertIn("kesildi, tamamı: " + steward_ask.decisions_path(), out)
        self.assertLess(len(out), steward_ask.DECISIONS_MAX_CHARS + 400)
        self.assertTrue(set(out.splitlines()[3:]) <= set(lines))        # yarım satır yok
        self.assertIn("older part cut", section("y" * 9000, "en"))
        self.assertEqual(section("- kısa\n").splitlines()[1:], ["## Sahibin güncel kalıcı kararları (owner_decisions.md)", "- kısa"])


class AskBaseDigitsTest(unittest.TestCase):
    """P5-15: adında rakam olan kayıtsız oturumun soruları da tarih eki atılmış tek projede toplanır."""

    def test_date_suffix_is_dropped(self):
        for name, base in (("wifi5gppr20261010", "wifi5gppr"), ("wifi5gppr20261010_3", "wifi5gppr"), ("wifi5gppr_2", "wifi5gppr"), ("wifi5gppr", "wifi5gppr"),
                           ("mecdtfl20261010_3", "mecdtfl"), ("hc58_2", "hc"), ("a_b20261010", "a_b"), ("20261010", "20261010"), ("", "")):
            self.assertEqual(sw._ask_base(name), base, name)


class RoutingSyncTest(_Tmp):
    """P5-11: yönerge eşitlemesi kullanıcının bağını, satır sonlarını ve blok dışını korur (gerçek ~/.codex, ~/.gemini YOK)."""

    def _sync(self, text, on=True):
        with mock.patch.object(routing, "routing_text", lambda: text), mock.patch.object(routing, "routing_guidance_enabled", lambda: on):
            return routing.sync_global_files(os.path.join(self.dir.name, "yok", "AGENTS.md"), self.path)["agy"]

    def _raw(self, path=None):
        with open(path or self.path, "rb") as f:
            return f.read().decode("utf-8")

    def setUp(self):
        super().setUp()
        self.path = os.path.join(self.dir.name, "GEMINI.md")

    def test_symlink_is_kept_when_the_block_is_removed(self):
        target = os.path.join(self.dir.name, "dotfiles.md")
        open(target, "w").close()
        os.symlink(target, self.path)
        self.assertEqual(self._sync("yönerge\n"), "written")
        self.assertEqual(self._sync("", on=False), "removed")
        self.assertTrue(os.path.islink(self.path))
        self.assertEqual(self._raw(target), "")
        self.assertEqual((self._sync("", on=False), self._sync("yönerge\n")), ("unchanged", "written"))
        self.assertIn("yönerge", self._raw(target))

    def test_markers_inside_the_text_leave_no_residue(self):
        for text in ("a\n" + routing.BLOCK_END + "\nb\n", f"{routing.BLOCK_BEGIN}\na\nb\n{routing.BLOCK_END}\n"):
            with open(self.path, "w", encoding="utf-8") as f:
                f.write("kullanıcı\n")
            self.assertEqual((self._sync(text), self._sync(text)), ("written", "unchanged"), text)
            self.assertEqual(self._sync("", on=False), "removed")
            self.assertEqual(self._raw(), "kullanıcı\n")

    def test_crlf_file_stays_crlf(self):
        with open(self.path, "wb") as f:
            f.write("bir\r\niki\r\n".encode())
        self.assertEqual((self._sync("y1\ny2\n"), self._sync("y1\ny2\n")), ("written", "unchanged"))
        self.assertEqual(self._raw(), f"bir\r\niki\r\n\r\n{routing.BLOCK_BEGIN}\r\ny1\r\ny2\r\n{routing.BLOCK_END}\r\n")
        self.assertEqual(self._sync("", on=False), "removed")
        self.assertEqual(self._raw(), "bir\r\niki\r\n")


if __name__ == "__main__":
    unittest.main()
