"""rsstew incelemesi 22 Ara 2026, Parça 5 (küçük modüller) düzeltmelerinin testleri. Canlı tmux/CLI/ağ YOK.
Çalıştırma: python3 -m unittest discover -s py/tests"""
import os
import sys
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from steward_testlib import _Tmp  # noqa: E402
from claudeops import steward as sw, steward_advance as sa, steward_nowork as snw  # noqa: E402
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


if __name__ == "__main__":
    unittest.main()
