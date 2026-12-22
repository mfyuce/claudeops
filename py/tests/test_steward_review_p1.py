"""rsstew incelemesi 22 Ara 2026, Parça 1 (web_steward.py 1-3150) düzeltmelerinin testleri. Canlı tmux/CLI/ağ YOK.
Çalıştırma: python3 -m unittest discover -s py/tests"""
import json
import os
import sys
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from steward_testlib import _Tmp  # noqa: E402
from test_steward_remote import HOST, _Remote, _row  # noqa: E402
from claudeops import settings, steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402
from claudeops.session import Session  # noqa: E402


class _Local(_Tmp):
    """Kayıtlı yerel proje `hcr`, sahte oturum listesi (`self.live`), gönderimler `self.sent`, eylemler `self.acts`."""

    def setUp(self):
        super().setUp()
        ws._reset_contexts()
        self.addCleanup(ws._reset_contexts)
        ws._SENT_UNMARKED.clear()
        self.addCleanup(ws._SENT_UNMARKED.clear)
        ws._DENIED_LOGGED.clear()
        ws._DID_DONE.clear()
        sw.save_projects({"hcr": sw.Project(name="hcr", phase="planned")})
        self.live, self.sent, self.acts = [], [], []
        for p in (mock.patch.object(ws, "_scan", lambda: list(self.live)),
                  mock.patch.object(ws, "_act", self._act),
                  mock.patch.object(ws, "_send", lambda n, c, m, **k: self.sent.append((n, m)) or True),
                  mock.patch.object(ws, "is_tmux_backed", lambda pid: True),
                  mock.patch.object(ws, "_proc_born", lambda pid: 0.0),
                  mock.patch.object(ws, "_live_ho_done", lambda s: False),
                  mock.patch.object(ws, "_dialog_refusal", lambda s, sid="default": None),
                  mock.patch.object(ws, "_session_waiting", lambda s: False),
                  mock.patch.object(ws, "_main_model_effort", lambda *a, **k: ("", "")),
                  mock.patch.object(ws, "_cwd_resolver", lambda: (lambda n: "")),
                  mock.patch.object(ws, "_notify", lambda *a, **k: False)):
            p.start()
            self.addCleanup(p.stop)

    def _act(self, name, *a, **k):
        self.acts.append((name, a, k))
        return {"ok": True}

    def run_session(self, *names):
        self.live[:] = [Session(name=n, pid=4000000 + i, cli="claude") for i, n in enumerate(names)]

    def events(self, name):
        return [e for e in sw.tail_log(200) if e["event"] == name]


class ManualNamesakeTest(_Local):
    """P1-02: sahibin PROJE ADIYLA açtığı oturuma beyin/motor dokunmaz."""

    def setUp(self):
        super().setUp()
        sw.save_state({"owned": {"hcr": "hcr20261110_1"}})
        settings.save_settings({"steward": {"enabled": "on", "mode": "act"}})

    def test_brain_actions_refused_on_owner_session(self):
        self.run_session("hcr")
        for fn, extra in ((ws.http_directive, {"text": "yeni özelliği yaz"}), (ws.http_handover, {}), (ws.http_stop, {}),
                          (ws.http_restart, {"text": "yeni özelliği yaz"})):
            res = fn(dict(name="hcr", actor="brain", **extra))
            self.assertEqual(res.get("code"), "manual_session_running", (fn.__name__, res))
        self.assertEqual(ws._target("hcr", "engine")["code"], "manual_session_running")
        self.assertEqual((self.sent, self.acts), ([], []))
        self.assertFalse(sw.load_state().get("ho_pending"))

    def test_human_and_own_session_unchanged(self):
        self.run_session("hcr")
        self.assertIsNone(ws._target("hcr", ""))                    # insan bugünkü gibi
        self.run_session("hcr20261110_1")
        self.assertIsNone(ws._target("hcr", "brain"))               # canlı adaş yok: ad projedir
        stale = ws._world("default")
        sw.save_state({"owned": {"hcr": "hcr"}})
        self.run_session("hcr")                                     # değnekçinin tick içinde az önce açtığı oturum
        self.assertIsNone(ws._target("hcr", "engine", world=stale))


class HeldDirectiveTest(_Local):
    """P1-03: `ho_on_open` yolunda gönderilmeyen direktif metni devirden sonraki taze oturuma gider."""
    TEXT = "raporun üçüncü bölümünü yeniden yaz"

    def _open_with_handover(self, **kw):
        def ensure(name, **k):
            self.run_session("hcr")
            state = sw.load_state()
            state["ho_pending"] = {"hcr": time.time()}
            sw.save_state(state)
            return {"ok": True, "started": True, "ho_on_open": True}
        with mock.patch.object(ws, "_ensure_running", ensure):
            return ws.http_directive(dict(name="hcr", text=self.TEXT, **kw))

    def test_text_reaches_the_session_opened_after_handover(self):
        res = self._open_with_handover()
        self.assertEqual((res["ok"], res["skipped"], self.sent), (True, "ho_on_open", []), res)
        p = sw.load_projects()["hcr"]
        ws._give_directive(p, "ara mesaj", cfg=ws.steward_config(), host="")      # eski oturum hâlâ devir yazıyor: metin ona gitmez
        self.assertNotIn(self.TEXT, self.sent[-1][1])
        state = sw.load_state()
        state["ho_pending"] = {}                                                   # plan_tick respawn'ı planlarken siler
        sw.save_state(state)
        with mock.patch.object(ws, "_ensure_running", lambda *a, **k: {"ok": True, "started": True}):
            res = ws._respawn_local("hcr", ws.steward_config(), sw.load_projects(), None, "")
        self.assertTrue(res["ok"], res)
        self.assertIn(self.TEXT, self.sent[-1][1])
        self.assertNotIn("held_directives", sw.load_state())
        ws._give_directive(p, "sonraki", cfg=ws.steward_config(), host="")        # bir kez gider
        self.assertNotIn(self.TEXT, self.sent[-1][1])

    def test_failed_send_keeps_the_text(self):
        self._open_with_handover()
        sw.save_state(dict(sw.load_state(), ho_pending={}))
        with mock.patch.object(ws, "_send", lambda *a, **k: False):
            res = ws._give_directive(sw.load_projects()["hcr"], "", cfg=ws.steward_config(), host="")
        self.assertFalse(res["ok"])
        self.assertEqual([h["text"] for h in sw.load_state()["held_directives"]["hcr"]], [self.TEXT])

    def test_unsaved_text_is_not_reported_ok(self):
        with mock.patch.object(ws, "_ensure_running", lambda *a, **k: {"ok": True, "started": True, "ho_on_open": True}), \
                mock.patch.object(sw, "save_state", side_effect=OSError(28, "No space left on device")):
            res = ws._give_directive(sw.load_projects()["hcr"], self.TEXT, cfg=ws.steward_config(), host="")
        self.assertEqual((res["ok"], res.get("code")), (False, "directive_not_saved"), res)


class SlowTextReadTest(_Remote):
    """P1-01: facts'i temiz dönen host, tek oturumun yavaş `term/chat`i yüzünden düşmüş sayılmaz."""

    def _views(self, facts_ok):
        for n in ("oiso", "oiso2"):
            sw.upsert_project(n, phase="planned", host=HOST)
        self.fake.set(HOST, [_row("oiso"), _row("oiso2")])
        world = ws._world()
        rt = ws._remote_snapshot([HOST])

        def get(path, host, query, timeout=None):
            if path == "/api/session/facts":
                if not facts_ok:
                    raise TimeoutError("read timed out")
                f = {"running": True, "started_age_s": 60, "context_tokens": 10}
                return {"ok": True, "api": 1, "capabilities": ["session_facts"],
                        "sessions": {"oiso": dict(f, last_assistant="tamam"), "oiso2": dict(f, last_assistant="")}}, 200
            raise TimeoutError("read timed out")
        with mock.patch.object(ws._remote, "get", get):
            views = ws._remote_views(world, rt=rt)
        return rt, {v.name: v.last_assistant for v in views}

    def test_clean_facts_host_not_blamed(self):
        rt, texts = self._views(True)
        self.assertEqual(texts.get("oiso"), "tamam")
        self.assertNotIn(HOST, rt.failed)

    def test_failed_facts_still_blames(self):
        self.assertIn(HOST, self._views(False)[0].failed)


class SentButUnrecordedTest(_Local):
    """P1-04: mesaj gittikten sonraki HER kayıt hatası (disk dolu dahil) yutulur, cevap ikinci kez gitmez."""

    def test_disk_full_does_not_resend(self):
        self.run_session("hcr")
        q = sw.add_question("hcr", "Hangi dergi?", source="ask")
        sw.answer_question(q.id, "Birincisi")
        q = next(x for x in sw.load_questions() if x.id == q.id)
        full = OSError(28, "No space left on device")
        p = sw.load_projects()["hcr"]
        with mock.patch.object(sw, "mark_delivered", side_effect=full), mock.patch.object(sw, "upsert_project", side_effect=full), \
                mock.patch.object(sw, "save_state", side_effect=full):
            for _ in range(2):
                res = ws._give_directive(p, "", answer=q, reason="answer", cfg=ws.steward_config(), host="")
                self.assertTrue(res["ok"], res)
        self.assertEqual(len(self.sent), 1)
        self.assertEqual(ws._give_directive(p, "", answer=q, reason="answer", cfg=ws.steward_config(), host="").get("skipped"),
                         "already sent")
        self.assertTrue(next(x for x in sw.load_questions() if x.id == q.id).delivered_at)      # disk açıldı: işaret yazıldı


class SyntheticUsageTest(unittest.TestCase):
    """P1-05: `<synthetic>` hata satırı (token'lar 0) bağlam ölçümü sayılmaz."""

    def test_skips_to_the_last_real_turn(self):
        def row(model, n):
            return json.dumps({"type": "assistant", "message": {"role": "assistant", "model": model, "usage": {
                "input_tokens": n, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}}})
        real, zero = row("claude-opus-5-6", 234892), row("<synthetic>", 0)
        self.assertEqual(ws._context_from_tail("\n".join([real, zero])), ("usage", 234892))
        self.assertEqual(ws._context_from_tail(zero), (None, None))
        cut = json.dumps({"type": "system", "subtype": "compact_boundary", "compactMetadata": {"postTokens": 20270}})
        self.assertEqual(ws._context_from_tail("\n".join([real, cut, zero])), ("boundary", 20270))


class FreshStartFlagTest(_Local):
    """P1-06: `fresh_start` bayrağı yalnız başlatma GERÇEKTEN olunca tüketilir."""

    def test_failed_start_keeps_the_flag(self):
        sw.save_state({"fresh_start": {"hcr": 1.0}})
        seen = []

        def ensure(name, **k):
            seen.append(k["fresh"])
            if len(seen) == 1:
                return {"ok": False, "code": "start_backoff", "error": "start backoff"}
            self.run_session("hcr")
            return {"ok": True, "started": True}
        p, cfg = sw.load_projects()["hcr"], ws.steward_config()
        with mock.patch.object(ws, "_ensure_running", ensure):
            self.assertFalse(ws._give_directive(p, "x", cfg=cfg, host="")["ok"])
            self.assertTrue(ws._give_directive(p, "x", cfg=cfg, host="")["ok"])
        self.assertEqual(seen, [True, True])
        self.assertNotIn("fresh_start", sw.load_state())


class StopIsExactTest(_Local):
    """P1-07: tam ada karar veren üç durdurma `exact=True` ister (bayat taramada `unique_base` ile `hc58` ölmesin)."""

    def test_all_three_stops(self):
        cfg = ws.steward_config()
        with mock.patch.object(ws, "_live_sessions", lambda n, sid="default": []):
            self.assertIsNone(ws._stop_exact_and_wait("hcr", "hcr", "tr", "default"))
        self.run_session("hcr")
        with mock.patch.object(ws, "_ensure_running", lambda *a, **k: {"ok": False}):
            ws._respawn_local("hcr", cfg, sw.load_projects(), None, "")
        with mock.patch.object(ws, "_target", lambda *a, **k: None):
            ws._apply(sw.Action("stop", "hcr", "t"), cfg, sw.load_projects())
        stops = [k.get("exact") for n, _a, k in self.acts if n == "stop"]
        self.assertEqual(stops, [True, True, True])


if __name__ == "__main__":
    unittest.main()
