"""rsstew incelemesi 22 Ara 2026, Parça 2 (web_steward.py 3150-6300) düzeltmelerinin testleri. Canlı tmux/CLI/ağ YOK.
Çalıştırma: python3 -m unittest discover -s py/tests"""
import json
import os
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
from claudeops import settings, steward as sw, steward_quota as sq  # noqa: E402
from claudeops.commands import steward as cli, web_steward as ws  # noqa: E402


class _Quota(_Tmp):
    """Kota belleği ve `quota.json` test başına ayrı; bildirimler `self.notes`."""

    def setUp(self):
        super().setUp()
        ws._reset_contexts()
        self.addCleanup(ws._reset_contexts)
        saved = dict(ws._QUOTA)
        self.addCleanup(lambda: (ws._QUOTA.clear(), ws._QUOTA.update(saved)))
        self.qf = os.path.join(self.dir.name, "quota.json")
        self.notes = []
        for p in (mock.patch.object(ws, "QUOTA_FILE", self.qf),
                  mock.patch.object(ws, "notify_phone", lambda text, **k: self.notes.append(text) or True)):
            p.start()
            self.addCleanup(p.stop)
        self.restart()

    def restart(self):
        """Servis yeniden başladı: bellek boş, dosya duruyor."""
        ws._QUOTA.clear()
        ws._QUOTA.update(at=0.0, busy=False, usage=None, decision=None, stopped=False, level=0, closed=[], closed_at=0.0,
                         ok_polls=0, idle_alarm_at=0.0)

    def saved_file(self, **kw):
        with open(self.qf, "w", encoding="utf-8") as f:
            json.dump(kw, f)

    def ok_polls(self, n=2):
        for _ in range(n):
            ws._quota_reopen_check(sq.Decision(action="ok"), sq.Usage(week_pct=10.0))


class QuotaReopenTest(_Quota):
    """P2-08: kota bekçisi sahibin kapalı tuttuğu değnekçiyi kendiliğinden açmaz."""

    def _closed_by_quota(self):
        settings.save_settings({"steward": {"enabled": "off"}, "steward_quota": {"mode": "manual"}})
        self.saved_file(decision={"action": "shutdown"}, closed=["default"], closed_at=1000.0)
        ws._quota_restore()

    def test_reopens_what_only_the_guard_closed(self):
        self._closed_by_quota()
        self.ok_polls()
        self.assertTrue(settings.steward_config().enabled)

    def test_human_off_after_the_guard_closed_wins(self):
        for off in (lambda: ws.http_enable({"enabled": False}),
                    lambda: cli.cmd_toggle(types.SimpleNamespace(action="off", all=False, steward="default")),
                    lambda: cli.cmd_toggle(types.SimpleNamespace(action="off", all=True, steward="default")),
                    lambda: ws.http_shutdown({})):
            sw.save_state({})
            self.restart()
            self._closed_by_quota()
            with mock.patch("builtins.print"):
                off()
            self.ok_polls()
            self.assertFalse(settings.steward_config().enabled)
            self.assertEqual(ws._QUOTA["closed"], [])

    def test_old_human_off_does_not_block_a_later_guard_close(self):
        ws.http_enable({"enabled": False})
        ws.http_enable({"enabled": True})
        ws._quota_stop("t")
        self.assertFalse(settings.steward_config().enabled)
        ws._QUOTA["closed_at"] = 1000.0
        self.ok_polls()
        self.assertTrue(settings.steward_config().enabled)

    def test_mode_off_forgets_the_stale_list(self):
        self._closed_by_quota()
        self.restart()
        settings.save_settings({"steward_quota": {"mode": "off"}})
        ws.quota_tick()
        with open(self.qf, encoding="utf-8") as f:
            self.assertEqual(json.load(f)["closed"], [])
        settings.save_settings({"steward_quota": {"mode": "manual"}})      # haftalar sonra kip yeniden açıldı
        self.restart()
        ws._quota_restore()
        self.ok_polls()
        self.assertFalse(settings.steward_config().enabled)
        self.assertEqual(ws._QUOTA["level"], 0)


class _Tick(_Quota):
    """`act` kipinde gerçek `tick_once`: görünümler `self.views`, yönergeler `self.given` (proje, gerekçe)."""

    def setUp(self):
        super().setUp()
        self.views, self.given = [], []
        self.settings()
        for p in (mock.patch.object(ws, "_collect_views", lambda cfg, **k: list(self.views)),
                  mock.patch.object(ws, "_give_directive", self._give),
                  mock.patch.object(ws, "_scan", lambda: []),
                  mock.patch.object(ws, "_act", lambda *a, **k: {"ok": True}),
                  mock.patch.object(ws, "_closed_in_models", lambda n: n in self.closed),
                  mock.patch.object(ws, "_cwd_resolver", lambda: (lambda n: "")),
                  mock.patch.object(ws, "card_tick", lambda *a, **k: None),
                  mock.patch.object(ws, "jobs_tick", lambda *a, **k: False),
                  mock.patch.object(ws, "maybe_daily_summary", lambda *a, **k: None)):
            p.start()
            self.addCleanup(p.stop)
        self.closed = set()

    def settings(self, **kw):
        settings.save_settings({"steward": dict({"enabled": "on", "mode": "act", "daily_summary": "off"}, **kw)})

    def _give(self, p, text, **k):
        self.given.append((p.name, k.get("reason")))
        return {"ok": True, "started": True}

    def view(self, name, **kw):
        return sw.SessionView(name=name, **dict(dict(running=True, cwd="/tmp/x", cli="claude", busy=False, history_size=10,
                                                     tmux=True, started_at=1000.0, last_activity=1000.0), **kw))


class NoWorkReopenLimitsTest(_Tick):
    """P2-04: "iş yok" yeniden açması da bir başlatmadır; drain, kota ve başlatma sınırlarına uyar."""

    def setUp(self):
        super().setUp()
        self.names = [f"p{c}" for c in "abcdef"]
        for n in self.names:
            sw.upsert_project(n, phase="paused", cadence_minutes=0)
        sw.save_state({"no_work_paused": {n: {"at": 1.0, "sha": "x"} for n in self.names}})
        ctx = {"open_q": set(), "open_q_since": {}, "answer_pending": {}, "jobs": set(), "errors": [],
               "review": {n: "bulgu:approved" for n in self.names}}
        p = mock.patch.object(ws, "_close_ctx", lambda cfg, paths: ctx)
        p.start()
        self.addCleanup(p.stop)

    def tick(self, starts_left=None, **kw):
        self.settings(no_work_close="act", **kw)
        self.given.clear()
        res = ws.tick_once("t", starts_left=starts_left)
        self.assertTrue(res["ok"], res)
        return [n for n, r in self.given if r == "no_work_reopen"], res["started"]

    def test_drain_and_no_starts_left(self):
        self.assertEqual(self.tick(drain="on"), ([], 0))
        self.assertEqual(self.tick(starts_left=0), ([], 0))
        self.assertEqual(sorted(sw.load_state()["no_work_paused"]), self.names)       # kayıt durur

    def test_per_tick_limit_then_the_rest(self):
        self.assertEqual(self.tick(max_starts_per_tick=1), (["pa"], 1))
        self.assertEqual(self.tick(max_starts_per_tick=1), (["pb"], 1))
        self.assertEqual(sw.load_projects()["pc"].phase, "paused")

    def test_active_slots_and_closed(self):
        self.closed = {"pa"}
        sw.upsert_project("run", phase="planned", cadence_minutes=0)
        self.views = [self.view("run", busy=True)]
        self.assertEqual(self.tick(max_starts_per_tick=5, max_active=2), (["pb"], 1))
        self.assertEqual(self.tick(max_starts_per_tick=5, max_active=9, max_active_total=3), (["pc", "pd"], 2))

    def test_quota_drain(self):
        with mock.patch.object(ws, "quota_blocking", lambda: True):
            self.assertEqual(self.tick(), ([], 0))


class ShutdownWidenTest(_Tick):
    """P2-05: kısmi kapatma sürerken gelen tam kapatma, kota kapatması ve ikinci `only` yutulmaz."""

    def setUp(self):
        super().setUp()
        for n in ("pa", "pb"):
            sw.upsert_project(n, phase="planned", cadence_minutes=0)
        self.views = [self.view("pa", last_activity=1.0), self.view("pb", last_activity=1.0)]
        ws.shutdown_start(only=["pa"])
        ws.shutdown_tick()
        self.assertEqual(self.items(), {"pa": "ho"})

    def items(self):
        return {n: i["stage"] for n, i in sw.load_state()["shutdown"]["items"].items()}

    def test_full_request_upgrades_and_keeps_running_steps(self):
        res = ws.http_shutdown({})
        self.assertTrue(res["ok"] and not res.get("already"), res)
        self.assertFalse(settings.steward_config().enabled)
        ws.shutdown_tick()
        self.assertEqual(self.items(), {"pa": "ho", "pb": "ho"})
        self.assertNotIn("only", sw.load_state()["shutdown"])
        self.assertTrue(ws.http_shutdown({})["already"])

    def test_quota_stop_really_closes(self):
        ws._quota_stop("t")
        self.assertEqual((ws._QUOTA["closed"], settings.steward_config().enabled), (["default"], False))

    def test_second_only_is_added(self):
        self.assertTrue(ws.http_shutdown({"only": ["pb"]})["ok"])
        ws.shutdown_tick()
        self.assertEqual(self.items(), {"pa": "ho", "pb": "ho"})
        self.assertEqual({p.phase for p in sw.load_projects().values()}, {"paused"})
        self.assertTrue(settings.steward_config().enabled)
        self.assertEqual(sw.load_state()["shutdown"]["prev_phase"], {"pa": "planned", "pb": "planned"})
        self.assertTrue(ws.http_shutdown({"only": ["pa"]})["already"])


class RemoteHandoverLostTest(_Destructive):
    """P2-01: ulaşmayan uzak devir isteği yüzünden oturum notsuz durdurulup taze açılmaz."""

    def setUp(self):
        super().setUp()
        self.act()
        self.fake.set(HOST, [_row("oiso", context={"tokens": 400000})])

    def drop(self, error):
        self.fake.responses["/api/handover"] = [({"ok": False, "error": f"{HOST} unreachable: {error}", "code": "host_unreachable"}, 200)]

    def later(self, minutes=16):
        """`minutes` dk geçti: devir damgası geriye alınır, host yeniden erişilir."""
        ws._reset_contexts()
        with mock.patch.object(ws, "_backing_off", lambda h, now: False):
            st = sw.load_state()
            st["ho_pending"] = {n: t - minutes * 60 for n, t in (st.get("ho_pending") or {}).items()}
            sw.save_state(st)
            return [(a["kind"], a["name"]) for a in ws.tick_once("t")["actions"]]

    def test_refused_connection_undoes_and_asks_again(self):
        self.drop("<urlopen error [Errno 111] Connection refused>")
        ws.tick_once("t")
        self.assertEqual(sw.load_state().get("ho_pending"), {})
        self.assertEqual(self.later(), [("handover", "oiso")])
        self.assertEqual(self.paths_posted(), ["/api/handover"] * 2)

    def test_timeout_is_asked_once_more_then_grace_applies(self):
        self.drop("timed out")
        ws.tick_once("t")
        self.assertIn("oiso", sw.load_state()["ho_pending"])        # ulaşmış olabilir: READY beklenir
        self.assertEqual(self.later(), [("handover", "oiso")])
        self.assertNotIn("/api/stop", self.paths_posted())
        self.assertEqual(self.later(), [("respawn", "oiso")])       # ikinci istek ulaştı, süre doldu: eski kural
        self.assertFalse({"ho_unsure", "ho_reasked"} & set(sw.load_state()))

    def test_ready_after_a_lost_reply_respawns(self):
        self.drop("timed out")
        ws.tick_once("t")
        self.fake.facts["oiso"] = _facts("not yazıldı\nREADY FOR HANDOVER")
        self.assertEqual(self.later(1), [("respawn", "oiso")])

    def test_gate_refusal_undoes(self):
        for code in ("host_down", "manual_session_running"):
            sw.save_state({"ho_pending": {"oiso": 5.0}, "ho_close": {"oiso": "oiso"}})
            with mock.patch.object(ws, "_target", lambda *a, **k: {"ok": False, "error": "target denied", "code": code}):
                self.assertFalse(self.apply("handover")["ok"])
            st = sw.load_state()
            self.assertEqual((st["ho_pending"], st["ho_close"], list(st["pause_close"])), ({}, {}, ["oiso"]))

    def test_crash_while_sending_is_unsure(self):
        sw.save_state({"ho_pending": {"oiso": 5.0}})
        with mock.patch.object(ws, "_remote_handover", side_effect=RuntimeError("x")), self.assertRaises(RuntimeError):
            self.apply("handover")
        self.assertIn("oiso", sw.load_state()["ho_unsure"])


class RemoteRespawnRetryTest(_Destructive):
    """P2-02: uzak yeniden açmanın durdurma adımı geçici hatada düşünce iz korunur."""

    def setUp(self):
        super().setUp()
        self.act()
        self.notes = []
        for p in (mock.patch.object(ws, "_notify", lambda cfg, text, *a, **k: self.notes.append(text) or True),
                  mock.patch.object(ws, "_backing_off", lambda h, now: False)):
            p.start()
            self.addCleanup(p.stop)
        self.fake.set(HOST, [_row("oiso")])
        self.fake.facts["oiso"] = _facts("not yazıldı\nREADY FOR HANDOVER")
        sw.save_state({"ho_pending": {"oiso": 5.0}})

    def tick(self):
        return [(a["kind"], a["ok"]) for a in ws.tick_once("t")["actions"] if a["kind"] in ("respawn", "start")]

    def test_network_error_on_stop_is_retried(self):
        self.fake.responses["/api/stop"] = [({"ok": False, "error": f"{HOST} unreachable: timed out"}, 200)]
        self.assertEqual(self.tick(), [("respawn", False)])
        self.assertEqual(sw.load_state()["ho_pending"], {"oiso": 0.0})
        self.assertEqual(self.tick(), [("respawn", True)])
        self.assertEqual(self.paths_posted(), ["/api/stop", "/api/stop", "/api/start", "/api/term/input"])
        self.assertEqual((sw.load_state()["ho_pending"], sw.load_state().get("respawn_fail"), self.notes), ({}, {}, []))

    def test_one_notification_and_permanent_refusals(self):
        self.fake.responses["/api/stop"] = ({"ok": False, "error": f"{HOST} unreachable: timed out"}, 200)
        for _ in range(4):
            self.apply("respawn")
        self.assertEqual(len(self.notes), 1)
        sw.save_state({})
        for code in ("remote_too_old", "destructive_budget", "waiting_for"):
            with mock.patch.object(ws, "_remote_stop_and_wait", lambda *a, **k: {"ok": False, "code": code, "error": code}):
                self.assertFalse(self.apply("respawn")["ok"])
            self.assertFalse(sw.load_state().get("ho_pending"))


class DeferredCloseTest(_Destructive):
    """P2-03: host bütçesine takılan kapanış, sahibin paused yaptığı projeyi done yapmaz ve ikinci devir istemez."""

    def _two_paused(self, pause):
        self.act()
        for n in ("oiso", "oiso2"):
            sw.upsert_project(n, phase="paused", host=HOST)
            self.fake.facts[n] = _facts("not yazıldı\nREADY FOR HANDOVER")
        self.fake.set(HOST, [_row("oiso"), _row("oiso2")])
        sw.save_state(dict({"ho_pending": {"oiso": 5.0, "oiso2": 5.0}, "ho_close": {"oiso": "oiso", "oiso2": "oiso2"}}, **pause))
        ws.tick_once("t")
        self.assertEqual(self.paths_posted(), ["/api/stop"])
        st = sw.load_state()
        ws.tick_once("t")
        self.assertEqual([(p[0], p[2]["name"]) for p in self.posts()], [("/api/stop", "oiso"), ("/api/stop", "oiso2")])
        self.assertEqual({p.phase for p in sw.load_projects().values()}, {"paused"})
        self.assertFalse(sw.load_state()["ho_pending"])
        return st

    def test_second_paused_project_stays_paused(self):
        self._two_paused({})

    def test_pause_reason_survives(self):
        st = self._two_paused({"ho_pause": {"oiso2": "iş yok"}})
        self.assertEqual((st["ho_pending"], st["ho_close"], st["ho_pause"]), ({"oiso2": 0.0}, {"oiso2": "oiso2"}, {"oiso2": "iş yok"}))


class NoToolsVerdictTest(_Tick):
    """P2-06: "beyin araçsız kaldı" hükmü önceki GÖNDERİLEN tura bakar, `plan_tick`in bu tur için yazdığı damgaya değil."""

    def setUp(self):
        super().setUp()
        self.settings(tour_minutes=1)
        self.t0, self.restarts, self.last = 1_800_000_000.0, [], ""
        self.live = types.SimpleNamespace(name="degnekci", pid=1, cli="claude")
        for p in (mock.patch.object(ws, "_running", lambda n: self.live),
                  mock.patch.object(ws, "is_tmux_backed", lambda pid: True),
                  mock.patch.object(ws, "_session_waiting", lambda s: ""),
                  mock.patch.object(ws, "_dialog_refusal", lambda s, sid="default": None),
                  mock.patch.object(ws, "_send", lambda *a, **k: True),
                  mock.patch.object(ws, "_brain_last_text", lambda cfg: self.last),
                  mock.patch.object(ws, "brain_restart_for_stuck_input", lambda cfg: self.restarts.append(1) or {"ok": True}),
                  mock.patch.object(ws.time, "time", lambda: self.t0)):
            p.start()
            self.addCleanup(p.stop)

    def tour(self, minutes, delay=2.0):
        """`minutes` sonra zamanlı tur: `plan_tick` damgası `now`, gönderim `delay` sn sonra."""
        self.t0 += minutes * 60
        state = sw.load_state()
        state["last_tour"] = self.t0
        sw.save_state(state)
        self.t0 += delay
        self.assertTrue(ws.run_tour([])["ok"])

    def test_missing_tools_text_restarts_on_a_timer_tour(self):
        self.tour(0)
        self.last = "Araçlar yok, karar veremedim."
        self.tour(20)
        self.assertEqual(self.restarts, [1])

    def test_slow_tick_is_not_counted_as_a_call_free_tour(self):
        self.tour(0)
        sw.touch_brain_mcp("default", "call", self.t0 + 30)
        self.tour(20, delay=200)
        self.assertNotIn("tour_nocall", sw.load_state())
        self.assertEqual(self.restarts, [])


class JournalRetryTest(_Tick):
    """P2-09: kayıt anındaki geçici hata ya da yarıda kesilen pasif tarama oturumun sorusunu kaybettirmez."""

    def setUp(self):
        super().setUp()
        sw.upsert_project("pa", phase="planned", cadence_minutes=0)
        self.views = [self.view("pa", last_assistant="STEWARD-ASK: hangi dergiye gidelim?")]

    def test_lock_timeout_is_retried_next_tick(self):
        for error in (sw.LockTimeout("x"), OSError(28, "No space left on device")):
            sw.save_state({})
            before = len(sw.load_questions())
            with mock.patch.object(sw, "add_question_ex", side_effect=error):
                ws.tick_once("t")
            self.assertEqual([e["tries"] for e in sw.load_state()["act_journal"]], [1])
            ws.tick_once("t")
            self.assertGreaterEqual(len(sw.load_questions()), max(1, before))
            self.assertNotIn("act_journal", sw.load_state())

    def test_retry_is_bounded_and_other_errors_are_not_retried(self):
        with mock.patch.object(sw, "add_question_ex", side_effect=sw.LockTimeout("x")):
            for _ in range(ws.JOURNAL_MAX_TRIES if hasattr(ws, "JOURNAL_MAX_TRIES") else 5):
                self.assertFalse([e for e in sw.tail_log(200) if e["event"] == "action_journal_dropped"])
                ws.tick_once("t")
        self.assertNotIn("act_journal", sw.load_state())
        self.assertEqual(len([e for e in sw.tail_log(200) if e["event"] == "action_journal_dropped"]), 1)
        sw.save_state({})
        with mock.patch.object(sw, "add_question_ex", side_effect=ValueError("x")):
            ws.tick_once("t")
        self.assertNotIn("act_journal", sw.load_state())

    def test_passive_scan_survives_a_crash_and_a_lock_timeout(self):
        self.settings(enabled="off")
        for error in (KeyboardInterrupt(), sw.LockTimeout("x")):
            sw.save_state({})
            with mock.patch.object(ws, "_apply", side_effect=error):
                try:
                    ws.passive_scan(views=self.views)
                except KeyboardInterrupt:      # servis durdu
                    pass
            self.assertIn("act_journal", sw.load_state())
            ws.passive_scan(views=self.views)
            self.assertEqual([q.project for q in sw.open_questions()], ["pa"])
            self.assertNotIn("act_journal", sw.load_state())


class UnsentTourTest(_Tick):
    """P2-10: beyne gidemeyen tur "beyin çözemedi" sayılmaz."""

    def setUp(self):
        super().setUp()
        self.settings(tour_minutes=1)
        q = sw.add_question("degnekci", "ne yapayım?", source="brain")
        sw.answer_question(q.id, "ikincisi")
        self.qid = q.id
        self.now, self.tours = 2_000_000_000.0, 0
        p = mock.patch.object(ws.time, "time", lambda: self.now)
        p.start()
        self.addCleanup(p.stop)

    def _run(self, result, brain, ticks=4):
        def tour(items, **k):
            self.tours += 1
            return result
        self.views = [brain]
        kinds = []
        with mock.patch.object(ws, "run_tour", tour), mock.patch.object(ws, "brain_restart_for_stuck_input", lambda cfg: {"ok": True}):
            for _ in range(ticks):
                kinds += [a["kind"] for a in ws.tick_once("t")["actions"]]
                self.now += 3600
        return kinds

    def test_refused_and_failed_tours_do_not_count(self):
        for res in ({"ok": False, "code": "waiting_for", "error": "x"}, {"ok": False, "error": "send failed"}):
            kinds = self._run(res, self.view("degnekci"))
            self.assertNotIn("close_stale_answer", kinds)
            self.assertEqual(sw.load_state()["blocked_tours"], {self.qid: 0})
        self.assertEqual(self.tours, 8)
        self.assertIn("close_stale_answer", self._run({"ok": True}, self.view("degnekci")))      # gerçekten gördü ama çözemedi

    def test_no_tour_while_the_brain_waits_on_a_dialog(self):
        for kw in ({"waiting_for": "permission"}, {"question_open": True}):
            self._run({"ok": True}, self.view("degnekci", **kw))
        self.assertEqual(self.tours, 0)
        self.assertNotIn("blocked_tours", sw.load_state())


class ShutdownStartRaceTest(_Tick):
    """P2-11: kapatma durumu yazıldı, ayar henüz yazılmadı penceresinde döngü kapatmayı iptal etmez."""

    def test_tick_in_the_window_does_not_cancel(self):
        real, threads = settings.save_settings, []

        def slow(patch):
            t = threading.Thread(target=lambda: ws._shutdown_tick_inner("default", []))
            threads.append(t)
            t.start()
            t.join(0.5)
            return real(patch)
        with mock.patch.object(settings, "save_settings", slow):
            ws.shutdown_start()
        threads[0].join(10)
        self.assertFalse(sw.load_state()["shutdown"].get("cancelled"))
        self.assertFalse(settings.steward_config().enabled)


class QuotaDecisionRestoreTest(_Quota):
    """P2-12: servis yeniden başlayınca drain kararı ilk yoklamaya kadar kalkmaz."""

    def _boot(self, age, action="drain"):
        settings.save_settings({"steward_quota": {"mode": "manual"}})
        self.saved_file(at=time.time() - age, decision={"action": action, "cap": 80, "reason": "limit"})
        self.restart()
        with mock.patch.object(ws, "_quota_poll", lambda: None):       # kullanım okunamıyor
            ws.quota_tick()
        return ws.quota_blocking()

    def test_fresh_drain_is_restored_stale_is_not(self):
        self.assertTrue(self._boot(600))
        self.assertEqual(ws._QUOTA["decision"].reason, "limit")
        self.assertFalse(self._boot(600, "ok"))
        self.assertFalse(self._boot(3 * 86400))


class SummaryOnFullDiskTest(_Tmp):
    """P2-13: günlük sıkıştırması ya da durum yazımı düşse de aynı özet telefona yeniden gitmez."""

    def test_one_notification(self):
        full = OSError(28, "No space left on device")
        now = time.mktime((2026, 12, 22, 23, 0, 0, 0, 0, -1))
        date = time.strftime("%Y-%m-%d", time.localtime(now))
        for target in ("compact_log", "save_state"):
            sw.save_state({})
            notes = []
            with mock.patch.object(sw, target, side_effect=full), mock.patch.object(sw, "missed_summary_dates", lambda *a, **k: []), \
                    mock.patch.object(ws, "_notify", lambda cfg, text, *a: notes.append(text) or True):
                for _ in range(3):
                    try:
                        ws.maybe_daily_summary(ws.steward_config(), now)
                    except OSError:      # çağıran tick loglar
                        pass
            self.assertLessEqual(len(notes), 1, target)
            if target == "compact_log":
                self.assertEqual((len(notes), sw.load_state()["summary_date"]), (1, date))


class BrainWaitingNoticeTest(_Tmp):
    """P2-14: kutuda bekleyen beyin için "yeniden açıldı" bildirimi gitmez."""

    def start(self, waiting, retry=False):
        notes = []
        calls = iter([None])
        fakes = dict(_running=lambda n: next(calls, types.SimpleNamespace(name=n)), ensure_workspace=lambda cfg: None,
                     spawn_session=lambda **k: "spawned", detect_display=lambda: "", _wait_ready=lambda *a, **k: True,
                     _verify_brain_mcp=lambda *a: False, _session_waiting=lambda s: waiting, _scan_invalidate=lambda: None,
                     brain_spec=lambda sid: None, _notify=lambda cfg, text, *a: notes.append(text) or True,
                     inst_mod=mock.MagicMock(), guard_lock=mock.MagicMock())
        with mock.patch.multiple(ws, **fakes):
            self.assertTrue(ws.brain_start(ws.steward_config(), _mcp_retry=retry)["ok"])
        return notes

    def test_one_correct_notification(self):
        notes = self.start("permission")
        self.assertEqual(len(notes), 1, notes)
        self.assertIn("yeniden açılmadı", notes[0])
        self.assertIn("hâlâ bağlanmadı", self.start("", retry=True)[0])


class CloseNoteTest(_Tick):
    """P2-15: "iş yok" kapanışı sahibin tick sırasında yazdığı notu ve paused kararını ezmez."""

    def test_note_and_owner_pause_written_during_the_tick_survive(self):
        sw.upsert_project("pa", phase="planned", cadence_minutes=0, notes="eski")
        stale = sw.load_projects()
        sw.upsert_project("pa", phase="paused", notes="sahibin yeni notu")
        act = sw.Action("stop", "pa", "x", {"pause": {"project": "pa", "reason": ws.snw.NO_WORK_REASON}})
        with mock.patch.object(ws, "_target", lambda *a, **k: None), mock.patch.object(ws, "_running", lambda n: None):
            self.assertTrue(ws._apply(act, ws.steward_config(), stale)["ok"])
        notes = sw.load_projects()["pa"].notes
        self.assertTrue(notes.startswith("sahibin yeni notu\n[paused "), notes)
        self.assertNotIn("pa", sw.load_state().get("no_work_paused") or {})       # sahip durdurdu: motor kendiliğinden açmaz


class JobKickStartsNothingTest(_Tick):
    """P2-16: iş teslimi için ara tick oturum AÇMAZ (makine geneli başlatma bütçesi döngü turunundur)."""

    def test_due_project_waits_for_the_timer_tick(self):
        sw.upsert_project("pa", phase="planned", cadence_minutes=60)
        ws._KICKS.clear()
        self.addCleanup(ws._KICKS.clear)
        with mock.patch.object(ws.sj, "load_jobs", lambda *a, **k: [{"service": "varaka", "id": 1, "project": "pb"}]), \
                mock.patch.object(ws.sj, "pending_stage", lambda j: "done"), \
                mock.patch.object(ws.sj, "plan_job_deliveries", lambda views, projects, jobs, acts, st, now, world: ([], st)):
            self.assertTrue(ws._kick_delivery(ws.steward_config()))
            self.assertEqual(self.given, [])
            self.assertEqual(ws.tick_once("timer")["started"], 1)
        self.assertEqual(self.given, [("pa", "due")])


class QuotaModeOffNotBlockingTest(_Quota):
    """P2-08 + P2-12: servis kip kapalıyken açılırsa taze kayıtlı drain kararı geçerli sayılmaz."""

    def test_no_decision_while_the_mode_is_off(self):
        settings.save_settings({"steward_quota": {"mode": "off"}})
        self.saved_file(at=time.time() - 60, decision={"action": "drain"}, closed=["x"], closed_at=5.0)
        self.restart()
        ws.quota_tick()
        self.assertFalse(ws.quota_blocking())
        with open(self.qf, encoding="utf-8") as f:
            self.assertIsNone(json.load(f)["decision"])


if __name__ == "__main__":
    unittest.main()
