"""23 Ara 2026 inceleme düzeltmeleri (F11-1..F11-7): değnekçi canlı oturumu yanlış/eksik bilgiyle durdurmaz, bakılamayan TODO
"iş yok" sayılmaz, uzak okuma sayacı temiz okumada sıfırlanır. Geçici dizin; gerçek oturum, ağ, model YOK."""
import json
import os
import subprocess
import sys
import time
import unittest
from types import SimpleNamespace as NS
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from steward_testlib import _Tmp  # noqa: E402
from claudeops import settings, steward as sw  # noqa: E402
from claudeops.commands import web, web_steward as ws  # noqa: E402
from claudeops.paths import proc_stat_fields  # noqa: E402
from claudeops.providers import claude_provider as cp  # noqa: E402

OLD, NEW = "11111111-1111-4111-8111-111111111111", "22222222-2222-4222-8222-222222222222"


def _msg(role, text):
    return {"type": role, "message": {"role": role, "content": [{"type": "text", "text": text}] if role == "assistant" else text}}


DONE = [_msg("user", "işi ilerlet"), _msg("assistant", "READY FOR HANDOVER")]
WORKING = [_msg("user", "yeni iş"), _msg("assistant", "çalışıyorum")]


class LiveSessionStopTest(_Tmp):
    """F11-1, F11-2, F11-3: direktif canlı oturumu ancak KENDİ konuşması bitmiş, boşta ve yeniden açılabilirse durdurur."""

    def setUp(self):
        super().setUp()
        d = self.dir.name
        self.cwd, self.projects, self.sessions = (os.path.join(d, n) for n in ("w", "projects", "sessions"))
        for p in (self.cwd, self.sessions, os.path.join(self.projects, cp._encode_cwd(self.cwd))):
            os.makedirs(p)
        self.live = NS(name="p", cli="claude", cwd=self.cwd, pid=os.getpid(), sid=OLD, base="p")
        self.stops, self.sent = [], []
        ws._START_FAILS.clear()
        self.addCleanup(ws._START_FAILS.clear)
        for p in (mock.patch.object(cp, "PROJECTS_DIR", self.projects), mock.patch.object(cp, "SESSIONS_DIR", self.sessions),
                  mock.patch.object(ws.paths_mod, "SESSIONS_DIR", self.sessions),
                  mock.patch.object(ws, "tmux_capture", lambda *a, **k: ""),
                  mock.patch.object(ws, "find_sessions", lambda **k: [self.live]),
                  mock.patch.object(ws, "is_tmux_backed", lambda pid: True),
                  mock.patch.object(ws, "_send", lambda name, *a, **k: self.sent.append(name) or True),
                  mock.patch.object(ws, "_stop_exact_and_wait",
                                    lambda name, *a, **k: self.stops.append(name) or {"ok": False, "error": "test"})):
            p.start()
            self.addCleanup(p.stop)
        sw.upsert_project("p", phase="planned")

    def talk(self, sid, rows, age, title=""):
        path = os.path.join(self.projects, cp._encode_cwd(self.cwd), sid + ".jsonl")
        with open(path, "w", encoding="utf-8") as f:
            for r in ([{"type": "custom-title", "customTitle": title}] if title else []) + rows:
                f.write(json.dumps(dict(r, cwd=self.cwd, sessionId=sid)) + "\n")
        os.utime(path, (time.time() - age,) * 2)

    def record(self, sid, status="idle"):
        pid = self.live.pid
        with open(os.path.join(self.sessions, f"{pid}.json"), "w", encoding="utf-8") as f:
            json.dump({"pid": pid, "sessionId": sid, "procStart": proc_stat_fields(pid)[19], "cwd": self.cwd, "status": status,
                       "statusUpdatedAt": int((time.time() - 7200) * 1000)}, f)

    def directive(self):
        return ws._give_directive(sw.load_projects()["p"], "devam et", reason="directive")

    def test_titled_old_conversation_does_not_stop_the_live_one(self):
        self.talk(OLD, DONE, 3600, title="p")
        self.talk(NEW, WORKING, 1)
        self.assertEqual(cp.ClaudeProvider().resolve_resume_id(self.cwd, session_name="p"), OLD)     # düzen gerçekten yanıltıcı
        self.record(NEW)
        self.assertFalse(ws._live_ho_done(self.live))
        self.directive()
        self.assertEqual((self.stops, self.sent), ([], ["p"]))

    def test_own_finished_idle_conversation_is_still_reopened(self):
        self.talk(NEW, DONE, 3600)
        self.record(NEW)
        self.directive()
        self.assertEqual((self.stops, self.sent), (["p"], []))

    def test_unknown_or_working_process_is_not_stopped(self):
        self.talk(OLD, DONE, 3600, title="p")
        self.assertFalse(ws._live_ho_done(self.live))              # süreç kaydı yok: konuşma bilinmiyor
        for status in ("busy", "shell", "waiting", ""):             # `shell` 2 saattir açık: kapatma yine kabuğu öldürmez
            with self.subTest(status=status):
                self.record(OLD, status)
                self.assertFalse(ws._live_ho_done(self.live))

    def test_background_work_blocks_the_stop(self):
        self.talk(OLD, DONE, 3600)
        self.record(OLD)
        with mock.patch.object(ws, "subagent_active_for", lambda *a, **k: True):
            self.directive()
        self.assertEqual((self.stops, self.sent), ([], ["p"]))

    def test_no_stop_when_the_session_could_not_be_reopened(self):
        self.talk(OLD, DONE, 3600)
        self.record(OLD)
        ws._start_backoff_note("p", False)
        self.directive()
        self.assertEqual((self.stops, self.sent), ([], ["p"]))
        self.assertTrue(ws._ensure_running("p")["ok"])             # canlı oturum görüldü: kayıt silinir
        self.assertEqual(ws._start_backoff_remaining("p"), 0.0)
        for blocker in ("_model_endpoint_mismatch", "_api_blocked"):
            with self.subTest(blocker=blocker), mock.patch.object(ws, blocker, lambda n: {"ok": False, "code": "x"}):
                self.directive()
                self.assertEqual(self.stops, [])


class UncheckedTodoTest(_Tmp):
    """F11-4: bakılamayan TODO.md "0 açık iş" değildir."""

    def setUp(self):
        super().setUp()
        self.main, self.wt = os.path.join(self.dir.name, "main"), os.path.join(self.dir.name, "wt")
        git = ["git", "-C", self.main, "-c", "user.name=t", "-c", "user.email=t@example.com"]
        os.makedirs(self.main)
        subprocess.run(git + ["init", "-q"], check=True)
        subprocess.run(git + ["commit", "-q", "--allow-empty", "-m", "x"], check=True)
        subprocess.run(git + ["worktree", "add", "-q", self.wt], check=True, capture_output=True)

    def count(self, cwd, run=None):
        projects = {"p": sw.Project(name="p", phase="planned")}
        with mock.patch.object(ws, "_cwd_resolver", lambda: (lambda n: cwd)), \
                mock.patch.object(ws.subprocess, "run", run or subprocess.run):
            return ws._open_work_close_of(projects)("p")

    def todo(self, text):
        with open(os.path.join(self.main, "TODO.md"), "w", encoding="utf-8") as f:
            f.write(text)

    def test_timeout_and_unknown_folder_are_unknown(self):
        def slow(*a, **k):
            raise subprocess.TimeoutExpired("git", 5)
        self.todo("- [ ] (w) açık iş\n")
        self.assertEqual(self.count(self.wt), 1)
        self.assertIsNone(self.count(self.wt, slow))
        self.assertIsNone(self.count(""))
        self.assertIsNone(self.count(os.path.join(self.dir.name, "yok")))

    def test_one_slow_call_is_not_zero(self):
        self.todo("- [ ] (w) açık iş\n- [ ] Fable cila: x\n")
        real = subprocess.run
        for bad in range(1, 4):
            calls = []

            def flaky(*a, **k):
                calls.append(1)
                if len(calls) == bad:
                    raise subprocess.TimeoutExpired("git", 5)
                return real(*a, **k)
            with self.subTest(bad=bad):
                self.assertNotEqual(self.count(self.wt, flaky), 0)
        self.todo("- [ ] Fable cila: x\n")
        calls = []

        def second(*a, **k):
            calls.append(1)
            if len(calls) == 2:
                raise subprocess.TimeoutExpired("git", 5)
            return real(*a, **k)
        self.assertNotEqual(self.count(self.wt, second), 0)

    def test_really_missing_file_is_zero(self):
        self.assertEqual(self.count(self.wt), 0)
        plain = os.path.join(self.dir.name, "duz")
        os.makedirs(plain)
        with mock.patch.dict(os.environ, {"GIT_CEILING_DIRECTORIES": self.dir.name}):
            self.assertEqual(self.count(plain), 0)


class RemoteReadStreakTest(unittest.TestCase):
    """F11-5: aradaki temiz okuma "art arda" sayacını sıfırlar."""

    def setUp(self):
        ws._HOST_HEALTH.clear()
        ws._CAPS.clear()
        self.addCleanup(ws._HOST_HEALTH.clear)
        self.addCleanup(ws._CAPS.clear)

    def tick(self, get, now):
        world = NS(hosts={"p": "h"}, registered_project=lambda name, blueprint=None: "")
        rt = ws._RemoteTick(now=now, statuses={"h": {"sessions": [{"name": "p", "running": True, "cli": "claude"}]}}, fresh=frozenset({"h"}))
        with mock.patch.object(ws, "_remote", NS(get=get)), mock.patch.object(ws.sw, "select_rows", lambda rows, w, f: rows), \
                mock.patch.object(ws, "_remote_key", lambda *a: ""), mock.patch.object(ws.sw, "log_event"):
            ws._remote_views(world, now, rt)
            ws._remote_tick_done(rt, None)
        return dict(ws._HOST_HEALTH.get("h") or {"streak": 0, "until": 0.0})

    @staticmethod
    def down(*a, **k):
        return {"ok": False, "error": "h unreachable: timed out"}, 0

    @staticmethod
    def new_host(path, *a, **k):
        if path == "/api/session/facts":
            return {"api": 2, "capabilities": ["session_facts"], "sessions": {"p": {"running": True, "last_assistant": "x"}}}, 200
        return {"ok": True, "supported": True, "assistant": "x"}, 200

    @staticmethod
    def old_host(path, *a, **k):
        return ({"error": "not found"}, 404) if path == "/api/session/facts" else ({"ok": True, "supported": True, "assistant": "x"}, 200)

    def test_clean_reads_reset_the_streak(self):
        for good in (self.new_host, self.old_host):
            with self.subTest(good=good.__name__):
                ws._HOST_HEALTH.clear()
                ws._CAPS.clear()
                seen = [self.tick(get, 1000.0 + 3600 * i) for i, get in enumerate([self.down, good, self.down, good, self.down])]
                self.assertEqual([h["streak"] for h in seen], [1, 0, 1, 0, 1])
                self.assertEqual(seen[-1]["until"], 0.0)

    def test_consecutive_failures_still_back_off(self):
        seen = [self.tick(self.down, 1000.0 + i) for i in range(ws.REMOTE_BACKOFF_TICKS)]
        self.assertGreater(seen[-1]["until"], 0.0)


class CloseContextErrorTest(_Tmp):
    """F11-6: ilerletme adayı/ders okunamazsa kapatma planı bunu "bekleyen yok" saymaz."""

    def test_errors_reach_the_close_context(self):
        cfg = sw.Config(enabled=True, mode="act", advance_findings=True, lessons_project="p")
        paths = sw.paths_for(cfg.sid)
        self.assertEqual(ws._close_ctx(cfg, paths)["errors"], [])
        for mod, fn in ((ws.sa, "candidates"), (ws.sl, "read_lessons")):
            with self.subTest(fn=fn), mock.patch.object(mod, fn, mock.Mock(side_effect=OSError("x"))), \
                    mock.patch.object(ws, "diag_log") as diag:
                self.assertTrue(ws._close_ctx(cfg, paths)["errors"])
                self.assertEqual((ws._advance_candidates(cfg) if fn == "candidates" else ws._lessons(cfg)), [])    # ötekiler sürer
                self.assertTrue(diag.called)


class BrainExactStopTest(_Tmp):
    """F11-7: tick önbelleğinde görünen ama kapanmış beyin yerine ad benzeri oturum durdurulmaz (gerçek `web._stop`)."""

    def test_similar_name_survives(self):
        settings.save_settings({"steward": {"enabled": "on", "mode": "act"}})
        cfg = ws.steward_config()
        from claudeops.session import Session
        other = Session(name=cfg.brain_name + "7", pid=4242)
        self.assertEqual(other.base, cfg.brain_name)      # ad benzeri düşüşünün gerçekten yakaladığı ad
        killed = []
        ws.configure(stop=web._stop)
        self.addCleanup(ws._ACTIONS.pop, "stop", None)
        with mock.patch.object(web, "_shared_find_sessions", lambda since: [other]), \
                mock.patch.object(web.inst_mod, "get_instance", lambda n: None), \
                mock.patch.object(web, "guard_lock", mock.MagicMock()), \
                mock.patch.object(web, "scanned_at", lambda s: 0.0), \
                mock.patch.object(web, "kill_session_and_parent", lambda pid, **k: killed.append(pid) or {}), \
                mock.patch.object(web.web_agents, "parent_closed", lambda *a: None), \
                mock.patch.object(ws, "_running", lambda n: NS(name=n, cli="claude", pid=1)), \
                mock.patch.object(ws, "_session_waiting", lambda s: ""), \
                mock.patch.object(ws.time, "sleep", lambda s: None), \
                mock.patch.object(ws, "brain_start", lambda c, **k: {"ok": True, "started": True}):
            self.assertEqual(ws.brain_stop(cfg), {"ok": True, "stopped": False})
            self.assertEqual(ws.brain_restart_for_stuck_input(cfg), {"ok": True, "started": True})
        self.assertEqual(killed, [])


if __name__ == "__main__":
    unittest.main()
