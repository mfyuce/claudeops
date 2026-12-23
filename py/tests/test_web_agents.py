"""`/api/agents/*` mantığı (`web_agents`) sahte `ops` ile: gerçek spawn/tmux/ağ YOK, kayıt defteri geçici dizinde."""
import os
import sys
import tempfile
import time
import unittest
from types import SimpleNamespace as NS
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from claudeops import ucli_agents as ag  # noqa: E402
from claudeops import ucli_client as uc  # noqa: E402
from claudeops.commands import web_agents as wa  # noqa: E402

CATALOG = [{"id": "m-evren", "service": "evren", "efforts": ["medium", "high"]},
           {"id": "claude-sonnet-5-5", "service": "claude", "efforts": ["low", "medium", "high"]}]


class FakeOps:
    def __init__(self, parent_mode="read-only"):
        self.live = {"p": NS(name="p", cli="ucli", cwd="/proj", permission_mode=parent_mode)}
        self.calls = []
        self.start_result = {"ok": True}
        self.send_result = {"ok": True}
        self.taken = set()

    def sessions(self):
        return list(self.live.values())

    def name_taken(self, name):
        return name in self.taken

    def register(self, name, cwd, model, mode, effort):
        self.calls.append(("register", name, cwd, mode))

    def forget(self, name):
        self.calls.append(("forget", name))

    def start(self, name, model, permission_mode, effort, cli_opts):
        self.calls.append(("start", name, model, permission_mode, effort, dict(cli_opts)))
        if self.start_result.get("ok"):
            self.live[name] = NS(name=name, cli="ucli", cwd="/proj", permission_mode=permission_mode)
        return self.start_result

    def stop(self, name):
        self.calls.append(("stop", name))
        self.live.pop(name, None)
        return {"ok": True}

    def send(self, name, text):
        self.calls.append(("send", name, text))
        return self.send_result


class WaBase(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.ops = FakeOps()
        patches = [
            mock.patch.object(ag, "STATE_FILE", os.path.join(tmp.name, "a.json")),
            mock.patch.object(ag, "TOKEN_DIR", os.path.join(tmp.name, "t")),
            mock.patch.object(ag, "enabled", lambda: True),
            mock.patch.object(ag, "max_cost_usd", lambda: 2.0),
            mock.patch.object(wa, "models_catalog", lambda: CATALOG),
            mock.patch.object(wa, "diag_log", lambda *a, **k: None),
            mock.patch.object(wa, "_cost_usd", lambda name: 0.5),
            mock.patch.object(uc, "read_status_file", lambda cwd, n: self.status),
            mock.patch.object(uc, "read_chat_history", lambda cwd, n: self.history),
        ]
        self.status, self.history = None, []
        for p in patches:
            p.start()
            self.addCleanup(p.stop)
        wa._MISSES.clear()
        wa._TOKEN_MISS_COUNT.clear()

    AGENT = ("agent", "p")

    def start(self, caller=AGENT, **kw):
        data = {"model": "m-evren", "effort": "high", "task": "do it\nnow", "mode": "read"}
        data.update(kw)
        return wa.handle_post("/api/agents/start", data, caller, self.ops)


class StartTests(WaBase):
    def test_start_ok_folds_task_and_passes_limits(self):
        body, st = self.start()
        self.assertEqual((body, st), ({"ok": True, "name": "p_aj1"}, 200))
        start = next(c for c in self.ops.calls if c[0] == "start")
        self.assertEqual(start[3], "read-only")
        self.assertEqual(start[5], {"service": "evren", "max_cost_usd": 2.0})
        self.assertIn(("send", "p_aj1", "do it now"), self.ops.calls)
        self.assertEqual(ag.get_child("p_aj1")["parent"], "p")

    def test_ask_setting_starts_child_with_ask_dir(self):
        with mock.patch.object(ag, "ask_enabled", lambda: True):
            self.assertTrue(self.start()[0]["ok"])
        start = next(c for c in self.ops.calls if c[0] == "start")
        self.assertEqual(start[5], {"service": "evren", "ask_dir": True, "max_cost_usd": 2.0})

    def test_ask_edit_setting_only_for_edit_mode(self):
        self.ops.live["p"].permission_mode = "allow-edit"
        with mock.patch.object(ag, "ask_edit_enabled", lambda: True), mock.patch.object(ag, "ask_enabled", lambda: True):
            self.assertTrue(self.start(mode="edit")[0]["ok"])
            self.assertTrue(self.start(mode="read")[0]["ok"])
        starts = [c for c in self.ops.calls if c[0] == "start"]
        self.assertEqual(starts[0][5], {"service": "evren", "ask_dir": True, "ask_edit": True,
                                        "permission_mode": "allow-edit", "max_cost_usd": 2.0})
        self.assertEqual(starts[1][5], {"service": "evren", "ask_dir": True, "max_cost_usd": 2.0})

    def test_edit_mode_with_ask_edit_validates_without_exec_write(self):
        """TBD#527 (b): ask_edit + edit modu eskiden 'ask_edit için exec_write gerekli' ile 502 veriyordu."""
        from claudeops.ucli_session_opts import validate_opts
        base = {"service": "evren", "ask_edit": True}
        self.assertIn("exec_write", validate_opts(base)[1])
        out, err = validate_opts({**base, "permission_mode": "allow-edit"})
        self.assertEqual(err, "")
        self.assertTrue(out["ask_edit"])
        self.assertNotIn("permission_mode", out, "ipucu çıktıya girmez")
        self.assertIn("exec_write", validate_opts({**base, "permission_mode": "read-only"})[1])

    def test_edit_agent_start_with_ask_edit_setting_reaches_the_real_validator(self):
        from claudeops.ucli_session_opts import validate_opts
        self.ops.live["p"].permission_mode = "allow-edit"
        with mock.patch.object(ag, "ask_edit_enabled", lambda: True):
            self.assertTrue(self.start(mode="edit")[0]["ok"])
        raw = next(c for c in self.ops.calls if c[0] == "start")[5]
        self.assertEqual(validate_opts(raw)[1], "")

    def test_child_sink_called_before_register(self):
        from claudeops import authz
        seen = []
        fn = lambda h, par, ch: seen.append((h, par, ch, [c[0] for c in self.ops.calls]))
        authz.add_child_sink(fn)
        self.addCleanup(lambda: authz._CHILD_SINKS.remove(fn))
        self.assertTrue(self.start()[0]["ok"])
        self.assertEqual(seen, [("", "p", "p_aj1", [])])      # kanca register/start'tan ÖNCE

    def test_child_sink_error_does_not_block_start(self):
        from claudeops import authz
        def boom(h, par, ch):
            raise RuntimeError("x")
        authz.add_child_sink(boom)
        self.addCleanup(lambda: authz._CHILD_SINKS.remove(boom))
        self.assertTrue(self.start()[0]["ok"])

    def test_third_live_child_refused(self):
        self.assertTrue(self.start()[0]["ok"])
        self.assertTrue(self.start()[0]["ok"])
        body, st = self.start()
        self.assertFalse(body["ok"])
        self.assertEqual(st, 429)

    def test_edit_needs_allow_edit_parent(self):
        body, st = self.start(mode="edit")
        self.assertFalse(body["ok"])
        self.assertEqual(st, 403)
        self.ops.live["p"].permission_mode = "allow-edit"
        body, _ = self.start(mode="edit")
        self.assertTrue(body["ok"])
        self.assertEqual([c for c in self.ops.calls if c[0] == "start"][0][3], "allow-edit")

    def test_validation(self):
        for kw in ({"model": "nope"}, {"mode": "root"}, {"task": "  "}, {"model": ""}):
            self.assertFalse(self.start(**kw)[0]["ok"], kw)

    def _started_effort(self, **kw):
        body, st = self.start(**kw)
        self.assertEqual((body["ok"], st), (True, 200), (kw, body))
        start = [c for c in self.ops.calls if c[0] == "start"][-1]
        self.assertEqual(ag.get_child(body["name"])["effort"], start[4])
        self.ops.live.pop(body["name"])                                 # canlı çocuk sınırına takılma
        ag.mark_stopped(body["name"], "test")
        return start[4]

    def test_unsupported_effort_is_ignored_not_rejected(self):
        # m-evren "low" desteklemiyor: verilmemiş sayılır = medium. Boş geçseydi panel ucli'nin EN YÜKSEK ön ayarını uygular.
        self.assertEqual(self._started_effort(effort="low"), "medium")
        self.assertEqual(self._started_effort(effort="max"), "medium")
        only_high = [{"id": "m-high", "service": "x", "efforts": ["high"]}]
        with mock.patch.object(wa, "models_catalog", lambda: only_high):
            self.assertEqual(self._started_effort(model="m-high", effort="low"), "")
        self.assertEqual(self._started_effort(model="claude-sonnet-5-5", effort="LOW"), "low")

    def test_ignored_effort_is_reported_to_the_client(self):
        body, st = self.start(effort="MAX")
        self.assertEqual(st, 200, body)
        self.assertEqual(body["effort_ignored"], "max")
        self.assertIn("m-evren", body["warning"])
        self.assertIn("medium, high", body["warning"])
        self.assertTrue(body["warning"].endswith("using medium"), body["warning"])
        for effort in ("high", ""):                                     # desteklenen / verilmemiş: bildirim yok
            ag.mark_stopped(body["name"], "stopped")                    # üst başına canlı çocuk sınırı
            self.ops.live.pop(body["name"], None)
            body, st = self.start(effort=effort)
            self.assertEqual(sorted(body), ["name", "ok"], body)

    def test_omitted_effort_is_medium_only_when_supported(self):
        self.assertEqual(self._started_effort(effort=""), "medium")
        only_high = [{"id": "m-high", "service": "x", "efforts": ["high"]}]
        with mock.patch.object(wa, "models_catalog", lambda: only_high):
            self.assertEqual(self._started_effort(model="m-high", effort=""), "")

    def test_child_cannot_start_and_parent_must_run(self):
        self.ops.live["p_aj1"] = NS(name="p_aj1", cli="ucli", cwd="/proj", permission_mode="read-only")
        body, st = self.start(caller=("agent", "p_aj1"))
        self.assertEqual(st, 403)
        del self.ops.live["p"]
        self.assertEqual(self.start()[1], 409)

    def test_human_needs_parent(self):
        self.assertFalse(self.start(caller=("human", ""))[0]["ok"])
        self.assertTrue(self.start(caller=("human", ""), parent="p")[0]["ok"])

    def test_start_failure_releases_and_forgets(self):
        self.ops.start_result = {"ok": False, "error": "boom"}
        body, st = self.start()
        self.assertEqual((body["ok"], body["error"], st), (False, "boom", 502))
        self.assertIn(("forget", "p_aj1"), self.ops.calls)
        self.ops.start_result = {"ok": True}
        self.assertTrue(self.start()[0]["ok"])          # ayrılan yuva tükenmedi

    def test_task_not_delivered_stops_child(self):
        self.ops.send_result = {"ok": False}
        body, _ = self.start()
        self.assertFalse(body["ok"])
        self.assertIn(("stop", "p_aj1"), self.ops.calls)

    def test_disabled(self):
        with mock.patch.object(ag, "enabled", lambda: False):
            self.assertEqual(self.start()[1], 403)
            self.assertEqual(wa.handle_get("/api/agents/models", {}, self.AGENT, self.ops)[1], 403)

    def test_disabled_still_lets_the_parent_stop_its_own_child(self):
        """Ayar kapatıldığında çalışan çocuk durdurulabilmeli (daraltıcı eylem); sahiplik kapısı ve öteki uçlar aynı kalır."""
        self.start()
        stop = lambda name, caller: wa.handle_post("/api/agents/stop", {"name": name}, caller, self.ops)     # noqa: E731
        with mock.patch.object(ag, "enabled", lambda: False):
            self.assertEqual(stop("p_aj1", ("agent", "other"))[1], 404)
            self.assertEqual(stop("p", self.AGENT)[1], 404, "kayıtlı çocuk olmayan oturum durdurulamaz")
            self.assertIn("p_aj1", self.ops.live)
            self.assertEqual(wa.handle_post("/api/agents/send", {"name": "p_aj1", "text": "x"}, self.AGENT, self.ops)[1], 403)
            self.assertEqual(stop("p_aj1", self.AGENT), ({"ok": True}, 200))
        self.assertNotIn("p_aj1", self.ops.live)
        self.assertEqual(ag.get_child("p_aj1")["status"], "stopped")


class QueryTests(WaBase):
    def setUp(self):
        super().setUp()
        self.start()

    def q(self, path, name="p_aj1", caller=WaBase.AGENT):
        return wa.handle_get(path, {"name": [name]}, caller, self.ops)

    def test_models(self):
        body, st = wa.handle_get("/api/agents/models", {}, self.AGENT, self.ops)
        self.assertEqual((st, body["models"]), (200, CATALOG))

    def test_status_states(self):
        self.status = {"activity": "waiting_for_model", "turns": 3}
        self.assertEqual(self.q("/api/agents/status")[0], {"ok": True, "state": "busy", "cost_usd": 0.5, "turns": 3})
        self.status = {"activity": "waiting_for_stdin", "turns": 1}
        ag.update_child("p_aj1", last_input_at=time.time() - 60)
        self.assertEqual(self.q("/api/agents/status")[0]["state"], "idle")
        ag.update_child("p_aj1", last_input_at=time.time())
        self.assertEqual(self.q("/api/agents/status")[0]["state"], "busy")      # girdi hemen gönderildi
        self.ops.stop("p_aj1")
        ag.mark_stopped("p_aj1")
        self.assertEqual(self.q("/api/agents/status")[0]["state"], "stopped")

    def test_waiting_input_when_child_has_pending_owner_question(self):
        from claudeops import ucli_ask
        self.status = {"activity": "waiting_for_model", "turns": 2}
        q = {"id": 3, "header": "Onay", "question": "x dosyası düzenlensin mi?", "options": ["evet", "hayır"]}
        with mock.patch.object(ucli_ask, "pending", lambda n: q if n == "p_aj1" else None):
            body = self.q("/api/agents/status")[0]
            self.assertEqual(body["state"], "waiting_input")
            self.assertEqual(body["question"], {"header": "Onay", "question": "x dosyası düzenlensin mi?"})
            self.assertEqual(self.q("/api/agents/result")[0]["state"], "waiting_input")
        self.assertEqual(self.q("/api/agents/status")[0]["state"], "busy")      # soru yok: eski davranış

    def test_result_is_last_assistant_after_last_user(self):
        self.status = {"activity": "waiting_for_stdin"}
        ag.update_child("p_aj1", last_input_at=0)
        self.history = [{"role": "user", "text": "q"}, {"role": "assistant", "text": "old"},
                        {"role": "user", "text": "q2"}, {"role": "tool", "text": "x"},
                        {"role": "assistant", "text": "answer"}, {"role": "assistant", "text": ""}]
        self.assertEqual(self.q("/api/agents/result")[0], {"ok": True, "state": "idle", "answer": "answer"})
        self.history.append({"role": "user", "text": "q3"})
        self.assertEqual(self.q("/api/agents/result")[0]["answer"], "")

    def test_result_readable_after_stop(self):
        self.history = [{"role": "user", "text": "q"}, {"role": "assistant", "text": "done"}]
        wa.handle_post("/api/agents/stop", {"name": "p_aj1"}, self.AGENT, self.ops)
        body, _ = self.q("/api/agents/result")
        self.assertEqual((body["state"], body["answer"]), ("stopped", "done"))

    def test_other_parent_cannot_see_or_touch(self):
        other = ("agent", "zzz")
        self.assertEqual(self.q("/api/agents/status", caller=other)[1], 404)
        self.assertEqual(wa.handle_post("/api/agents/stop", {"name": "p_aj1"}, other, self.ops)[1], 404)
        self.assertEqual(wa.handle_post("/api/agents/send", {"name": "p_aj1", "text": "x"}, other, self.ops)[1], 404)
        self.assertEqual(self.q("/api/agents/status", caller=("human", ""))[1], 200)
        self.assertEqual(self.q("/api/agents/status", name="nonexistent")[1], 404)

    def test_send_folds_and_refuses_stopped(self):
        body, _ = wa.handle_post("/api/agents/send", {"name": "p_aj1", "text": "a\nb"}, self.AGENT, self.ops)
        self.assertTrue(body["ok"])
        self.assertIn(("send", "p_aj1", "a b"), self.ops.calls)
        wa.handle_post("/api/agents/stop", {"name": "p_aj1"}, self.AGENT, self.ops)
        self.assertEqual(wa.handle_post("/api/agents/send", {"name": "p_aj1", "text": "x"}, self.AGENT, self.ops)[1], 409)


class LifecycleTests(WaBase):
    def test_parent_closed_stops_children_and_revokes(self):
        tok = open(ag.issue_token("p")).read()
        self.start()
        self.start()
        stopped = wa.parent_closed("p", self.ops)
        self.assertEqual(sorted(stopped), ["p_aj1", "p_aj2"])
        self.assertEqual([c for c in self.ops.calls if c[0] == "stop"], [("stop", "p_aj1"), ("stop", "p_aj2")])
        self.assertIsNone(ag.parent_for_token(tok))
        self.assertEqual(ag.get_child("p_aj1")["status"], "stopped")

    def test_parent_closed_does_not_mark_a_child_whose_stop_returned_ok_false(self):
        """TBD#528 (a)(1): `{ok:false}` sözlüğü başarısızlıktır; çocuk işaretlenmez, sonraki kapanışta yeniden denenir."""
        self.start()
        self.ops.stop = lambda name: {"ok": False, "error": "kill failed"}
        self.assertEqual(wa.parent_closed("p", self.ops), [])
        self.assertEqual(ag.get_child("p_aj1")["status"], "running")

    def test_parent_closed_marks_a_child_whose_stop_says_not_running(self):
        self.start()
        self.ops.stop = lambda name: {"ok": False, "error": "not_running"}
        self.assertEqual(wa.parent_closed("p", self.ops), ["p_aj1"])
        self.assertEqual(ag.get_child("p_aj1")["status"], "stopped")

    def test_parent_closed_marks_nothing_and_keeps_the_token_when_discovery_fails(self):
        """TBD#528 (a)(2): keşif hatası "çalışan yok" sayılmaz; çocuklar ops.stop OLMADAN işaretlenmez."""
        tok = open(ag.issue_token("p")).read()
        self.start()
        self.ops.sessions = mock.Mock(side_effect=RuntimeError("boom"))
        self.assertEqual(wa.parent_closed("p", self.ops), [])
        self.assertEqual(ag.get_child("p_aj1")["status"], "running")
        self.assertEqual([c for c in self.ops.calls if c[0] == "stop"], [])
        self.assertEqual(ag.parent_for_token(tok), "p", "token geçersiz kılınmadı: sonraki reap yeniden dener")

    def test_reap_debounces_then_closes_orphans(self):
        self.start()
        del self.ops.live["p"]
        self.assertEqual(wa.reap(self.ops), [])             # ilk gözlem: bekle
        self.assertIn("p_aj1", self.ops.live)
        self.assertEqual(wa.reap(self.ops), ["p_aj1"])      # ikinci art arda gözlem: çocuklar kapanır
        self.assertEqual(ag.get_child("p_aj1")["status"], "stopped")

    def test_reap_keeps_children_when_discovery_fails(self):
        self.start()
        self.ops.sessions = mock.Mock(side_effect=RuntimeError("boom"))
        for _ in range(3):
            wa.reap(self.ops)
        self.assertEqual(ag.get_child("p_aj1")["status"], "running")

    def _issue(self, name="p", age=3600.0):
        """`age` saniye önce verilmiş token; token metnini döndürür."""
        with open(ag.issue_token(name)) as f:
            tok = f.read()
        data = ag._load()
        data["parents"][name]["issued"] = time.time() - age
        ag._save(data)
        return tok

    def _reaps(self, n):
        for _ in range(n):
            wa.reap(self.ops)

    def test_reap_revokes_token_of_childless_closed_parent(self):
        """Çocuk açmadan kapanan üstün (CLI kendi çıktı, cops dışı kill) token'ı geçerli kalmaz."""
        tok = self._issue()
        self.ops.live = {"q": NS(name="q", cli="ucli", cwd="/proj")}
        self._reaps(wa._TOKEN_MISSES - 1)
        self.assertEqual(ag.parent_for_token(tok), "p", "ardışık gözlem dolmadan silinmez")
        self._reaps(1)
        self.assertIsNone(ag.parent_for_token(tok))
        self.assertFalse(os.path.exists(ag.token_file("p")))

    def test_reap_revokes_token_when_no_session_is_left(self):
        tok = self._issue()
        self.ops.live = {}
        self._reaps(wa._TOKEN_MISSES)
        self.assertIsNone(ag.parent_for_token(tok))

    def test_reap_keeps_token_of_running_parent(self):
        tok = self._issue()
        self._reaps(wa._TOKEN_MISSES * 3)
        self.assertEqual(ag.parent_for_token(tok), "p")

    def test_reap_keeps_fresh_token_of_session_not_yet_visible(self):
        """Yük altında açılan oturum taramada geç görünür: taze token kaç gözlem kaçırılırsa kaçırılsın silinmez."""
        tok = self._issue(age=30.0)
        self.ops.live = {}
        self._reaps(wa._TOKEN_MISSES * 3)
        self.assertEqual(ag.parent_for_token(tok), "p")
        self.assertTrue(os.path.exists(ag.token_file("p")))

    def test_reap_needs_consecutive_misses(self):
        tok = self._issue()
        live = self.ops.live
        for _ in range(3):
            self.ops.live = {}
            self._reaps(wa._TOKEN_MISSES - 1)
            self.ops.live = live
            self._reaps(1)
        self.assertEqual(ag.parent_for_token(tok), "p")

    def test_reap_discovery_failure_neither_revokes_nor_counts(self):
        tok = self._issue()
        self.ops.live = {}
        self._reaps(wa._TOKEN_MISSES - 1)
        good = self.ops.sessions
        self.ops.sessions = mock.Mock(side_effect=RuntimeError("boom"))
        self._reaps(wa._TOKEN_MISSES * 2)
        self.assertEqual(ag.parent_for_token(tok), "p")
        self.ops.sessions = good
        self._reaps(1)
        self.assertIsNone(ag.parent_for_token(tok))

    def test_reap_keeps_token_reissued_between_scan_and_revoke(self):
        """Aynı adla yeniden açılış tarama ile iptal arasına girerse yeni token yaşar."""
        self._issue()
        self.ops.live = {}
        self._reaps(wa._TOKEN_MISSES - 1)
        fresh = []

        def scan():
            with open(ag.issue_token("p")) as f:
                fresh.append(f.read())
            return []

        self.ops.sessions = scan
        self._reaps(1)
        self.assertEqual(ag.parent_for_token(fresh[0]), "p")

    def test_reap_closing_orphans_keeps_a_fresh_token(self):
        """Eski çocukları olan ad yeniden açılıyor: çocuklar kapanır, taze token kalır; eskiyince ayrıca süpürülür."""
        tok = self._issue(age=30.0)
        self.start()
        del self.ops.live["p"]
        self._reaps(wa._REAP_MISSES)
        self.assertEqual(ag.get_child("p_aj1")["status"], "stopped")
        self.assertEqual(ag.parent_for_token(tok), "p")

    def test_reap_tick_runs_when_disabled_while_a_token_is_valid(self):
        """Ayar kapalıyken kapanan üstün token'ı, ayar yeniden açılınca dirilmesin."""
        tok = self._issue()
        self.ops.live = {}
        with mock.patch.object(ag, "enabled", lambda: False):
            for _ in range(wa._TOKEN_MISSES):
                wa._reap_tick(self.ops)
        self.assertIsNone(ag.parent_for_token(tok))

    def test_reap_enforces_cost_cap(self):
        self.start()
        with mock.patch.object(wa, "_cost_usd", lambda n: 2.5):
            self.assertEqual(wa.reap(self.ops), ["p_aj1"])
        self.assertEqual(ag.get_child("p_aj1")["reason"], "cost_cap")
        self.assertIn(("stop", "p_aj1"), self.ops.calls)

    def test_reap_does_not_mark_a_child_whose_cost_cap_stop_failed(self):
        self.start()
        self.ops.stop = lambda name: {"ok": False, "error": "kill failed"}
        with mock.patch.object(wa, "_cost_usd", lambda n: 2.5):
            self.assertEqual(wa.reap(self.ops), [])
        self.assertEqual(ag.get_child("p_aj1")["status"], "running")

    def test_child_gone_with_no_exact_match_is_marked(self):
        self.start()

        def gone(name):
            self.ops.live.pop(name, None)
            return {"ok": False, "error": "no_exact_match"}

        self.ops.stop = gone
        self.assertEqual(wa.parent_closed("p", self.ops), ["p_aj1"])

    def test_no_exact_match_for_a_still_listed_child_is_a_failure(self):
        self.start()
        self.ops.stop = lambda name: {"ok": False, "error": "no_exact_match"}
        self.assertEqual(wa.parent_closed("p", self.ops), [])
        self.assertEqual(ag.get_child("p_aj1")["status"], "running")

    def test_undelivered_task_with_failed_stop_stays_running(self):
        self.ops.send_result = {"ok": False, "error": "question_open"}
        self.ops.stop = lambda name: {"ok": False, "error": "kill failed"}
        self.assertEqual(self.start()[1], 502)
        self.assertEqual(ag.get_child("p_aj1")["status"], "running")

    def test_reap_tick_runs_when_disabled_only_while_children_live(self):
        with mock.patch.object(wa, "reap") as reap:
            with mock.patch.object(ag, "enabled", lambda: False):
                wa._reap_tick(self.ops)
                reap.assert_not_called()
                with mock.patch.object(ag, "enabled", lambda: True):
                    self.start()
                wa._reap_tick(self.ops)
                reap.assert_called_once_with(self.ops)

    def test_parent_started_with_ask_edit_passes_it_to_edit_child(self):
        self.ops.live["p"].permission_mode = "allow-edit"
        argv = ["ucli", "code", "--allow-edit", "--ask-edit"]
        with mock.patch.object(ag, "read_cmdline", lambda pid: argv), \
                mock.patch.object(ag, "ask_edit_enabled", lambda: False):
            self.assertTrue(self.start(mode="edit")[0]["ok"])
            self.assertTrue(self.start(mode="read")[0]["ok"])
        edit, read = [c[5] for c in self.ops.calls if c[0] == "start"]
        self.assertTrue(edit["ask_edit"] and edit["ask_dir"])
        self.assertNotIn("ask_edit", read)


if __name__ == "__main__":
    unittest.main()
