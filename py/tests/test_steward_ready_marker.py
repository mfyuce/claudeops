"""STEWARD-NEXT ile beklenen tamamlanma işareti (`logs/x.done`) diskte belirince beynin eski `skip`i geçersiz olur
(canlı hata: oturum "tohum koşuları bitince (logs/pld_gen_seeds.done)" dedi, dosya oluştu, `skip_seen` sürdü)."""
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from steward_testlib import _Tmp  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

NOW = 100000.0
NEXT = "STEWARD-NEXT: tohum koşuları bitince (logs/pld_gen_seeds.done) tabloyu üret"
REL = "logs/pld_gen_seeds.done"


def _v(text=NEXT, **kw):
    base = dict(name="p", running=True, busy=False, last_assistant=text, last_activity=NOW - 3600, started_at=NOW - 7200)
    base.update(kw)
    return sw.SessionView(**base)


def _projects(**kw):
    return {"p": sw.Project(name="p", phase="planned", **kw)}


class ExtractTest(unittest.TestCase):
    def test_reported_line(self):
        self.assertEqual(sw.awaited_markers("Rapor.\n\n" + NEXT), [REL])

    def test_wait_words_and_marker_names(self):
        for text, want in (
                ("STEWARD-NEXT: koşu tamamlanınca (`out/FINISHED`)", ["out/FINISHED"]),
                ("STEWARD-NEXT: dosya oluşunca (DONE) devam", ["DONE"]),
                ("STEWARD-NEXT: KOŞU BİTİNCE (a/_SUCCESS)", ["a/_SUCCESS"]),
                ("STEWARD-NEXT: when the run finishes (runs/a.DONE) plot", ["runs/a.DONE"]),
                ("STEWARD-NEXT: when training completes (a.done)", ["a.done"]),
                ("STEWARD-NEXT: when (a.done) appears, merge", ["a.done"])):
            self.assertEqual(sw.awaited_markers(text), want, text)

    def test_cap_and_duplicates(self):
        t = "STEWARD-NEXT: bitince (a.done) (a.done) (b.done) (c.done) (d.done)"
        self.assertEqual(sw.awaited_markers(t), ["a.done", "b.done", "c.done"])

    def test_fail_closed(self):
        bad = ["/etc/x.done", "~/x.done", "../x.done", "a/../x.done", "a/..", "logs/x.done/", "a\x01.done", "a b.done",
               "x" * 300 + ".done", "logs/x.txt", "finished", "out/done", "x.done, y.done", ""]
        for p in bad:
            self.assertEqual(sw.awaited_markers(f"STEWARD-NEXT: bitince ({p})"), [], repr(p))
        for text in ("STEWARD-NEXT: bitince logs/x.done",                      # parantez yok
                     "STEWARD-NEXT: (logs/x.done) dosyasını sil",              # bekleme yok
                     "STEWARD-NEXT: yok",
                     "koşu bitince (logs/x.done)",                             # STEWARD-NEXT yok
                     "STEWARD-NEXT: bitince (logs/x.done)\nSTEWARD-NEXT: raporu yaz",   # son satır kazanır
                     ""):
            self.assertEqual(sw.awaited_markers(text), [], text)


class ReviewItemsTest(unittest.TestCase):
    def _items(self, ready, views=None, lang="tr", **kw):
        sigs = {}
        items = sw.review_items(views or [_v()], _projects(), sw.Config(lang=lang), NOW, [], [], sigs_out=sigs,
                                ready_check=ready, **kw)
        return items, sigs

    def test_old_skip_no_longer_applies_once_marker_exists(self):
        _, before = self._items(lambda v, paths: [])
        seen = {"p": {"at": NOW - 10, "sig": before["p"]}}
        self.assertEqual(self._items(lambda v, paths: [], skip_seen=seen)[0], [])
        items, after = self._items(lambda v, paths: list(paths), skip_seen=seen)
        self.assertEqual([i["name"] for i in items], ["p"])
        self.assertNotEqual(after["p"], before["p"])
        self.assertIn(REL, items[0]["contradictions"][-1])
        self.assertIn("steward_directive", items[0]["contradictions"][-1])
        # beyin bu yeni durumu da görüp `skip` ederse yine susar
        self.assertEqual(self._items(lambda v, paths: list(paths), skip_seen={"p": {"at": NOW, "sig": after["p"]}})[0], [])

    def test_signature_unchanged_when_nothing_ready(self):
        projects = _projects()
        plain = sw.item_signature(_v(), projects, [])
        self.assertEqual(sw.item_signature(_v(), projects, [], []), plain)
        self.assertEqual(self._items(lambda v, paths: [])[1]["p"], plain)
        self.assertEqual(self._items(None)[1]["p"], plain)
        self.assertNotEqual(sw.item_signature(_v(), projects, [], [REL]), plain)

    def test_english_line(self):
        items, _ = self._items(lambda v, paths: list(paths), lang="en")
        line = items[0]["contradictions"][-1]
        self.assertIn("now EXISTS", line)
        self.assertIn(REL, line)

    def test_only_requested_paths_count(self):
        items, sigs = self._items(lambda v, paths: ["başka.done"])
        self.assertNotIn("contradictions", items[0])
        self.assertEqual(sigs["p"], sw.item_signature(_v(), _projects(), []))

    def test_called_only_for_candidates(self):
        calls = []

        def ready(v, paths):
            calls.append((v.name, paths))
            return []
        self._items(ready, views=[_v(busy=True, started_at=NOW - 10)])      # aday değil
        self._items(ready, views=[_v()], open_work=lambda p: 0)             # açık iş yok: elenir
        self._items(ready, views=[_v(text="STEWARD-NEXT: raporu yaz")])     # işaret yok
        self.assertEqual(calls, [])
        self._items(ready)
        self.assertEqual(calls, [("p", [REL])])

    def test_exception_does_not_break_the_tick(self):
        def boom(v, paths):
            raise RuntimeError("x")
        with mock.patch.object(sw, "diag_log") as log:
            items, sigs = self._items(boom)
        self.assertEqual([i["name"] for i in items], ["p"])
        self.assertEqual(sigs["p"], sw.item_signature(_v(), _projects(), []))
        self.assertEqual(log.call_args[0][0], "ready_check_failed")

    def test_plan_tick_passes_it_to_the_tour(self):
        cfg = sw.Config(enabled=True, tour_minutes=1, brain_name="degnekci")
        brain = sw.SessionView(name="degnekci", running=True, busy=False)
        old = sw.item_signature(_v(), _projects(), [])
        state = {"skip_seen": {"p": {"at": NOW - 10, "sig": old}}}
        views = [brain, _v()]
        acts, _ = sw.plan_tick(views, _projects(), state, cfg, NOW, [], [], ready_check=lambda v, paths: [])
        self.assertEqual([a for a in acts if a.kind == "tour"], [])
        acts, st = sw.plan_tick(views, _projects(), state, cfg, NOW, [], [], ready_check=lambda v, paths: list(paths))
        tour = [a for a in acts if a.kind == "tour"]
        self.assertEqual([i["name"] for i in tour[0].payload["items"]], ["p"])
        self.assertNotEqual(st["tour_sig"]["p"], old)


class _FakeRemote:
    def __init__(self, answer):
        self.answer, self.calls = answer, []

    def get(self, path, host, query, timeout=None):
        self.calls.append((path, host, query, timeout))
        if isinstance(self.answer, Exception):
            raise self.answer
        return self.answer


class ReadyCheckTest(_Tmp):
    def setUp(self):
        super().setUp()
        self.root = os.path.join(self.dir.name, "proj")
        os.makedirs(os.path.join(self.root, "logs"))

    def _touch(self, path):
        with open(path, "w", encoding="utf-8"):
            pass

    def _check(self, paths, view=None, projects=None):
        with mock.patch.object(ws, "_cwd_resolver", lambda: lambda name: ""):
            return ws._ready_check_of(projects or _projects())(view or _v(cwd=self.root), paths)

    def test_local_existing_regular_file_only(self):
        self.assertEqual(self._check([REL]), [])
        os.makedirs(os.path.join(self.root, "dir.done"))
        self._touch(os.path.join(self.root, REL))
        self.assertEqual(self._check([REL, "dir.done", "yok.done"]), [REL])

    def test_local_project_folder_when_view_has_no_cwd(self):
        self._touch(os.path.join(self.root, REL))
        with mock.patch.object(ws, "_cwd_resolver", lambda: lambda name: self.root):
            self.assertEqual(ws._ready_check_of(_projects())(_v(), [REL]), [REL])
        self.assertEqual(self._check([REL], view=_v()), [])      # klasör bilinmiyor

    def test_local_symlink_escape_and_unsafe_paths_not_ready(self):
        outside = os.path.join(self.dir.name, "outside.done")
        self._touch(outside)
        os.symlink(outside, os.path.join(self.root, "link.done"))
        os.symlink(self.dir.name, os.path.join(self.root, "up"))
        self.assertEqual(self._check(["link.done", "up/outside.done", "../outside.done", outside]), [])

    def _remote(self, answer, gate=True, ref=("p20261129", "/srv/p")):
        fake = _FakeRemote(answer)
        # yerelde aynı yol VAR: uzak görünüm yerel dosya sistemine bakmamalı
        self._touch(os.path.join(self.root, REL))
        with mock.patch.object(ws, "_remote", fake), \
                mock.patch.object(ws, "_remote_files_gate", lambda host, sid="default": gate), \
                mock.patch.object(ws, "_remote_ref", lambda host, name, sid="": ref):
            got = self._check([REL], view=_v(cwd=self.root, host="far"), projects=_projects(host="far"))
        return got, fake.calls

    def test_remote_existing(self):
        got, calls = self._remote(({"ok": True, "text": ""}, 200))
        self.assertEqual(got, [REL])
        self.assertEqual(calls[0][:3], ("/api/files/read", "far", {"name": "p20261129", "path": "/srv/p/" + REL}))
        self.assertLessEqual(calls[0][3], ws.READY_REMOTE_TIMEOUT_SECONDS)

    def test_remote_failures_not_ready(self):
        for answer in (({"ok": False, "code": "files_not_found"}, 404), (None, 502), OSError("timeout")):
            self.assertEqual(self._remote(answer)[0], [], answer)
        ok = ({"ok": True, "text": ""}, 200)
        self.assertEqual(self._remote(ok, gate=False), ([], []))
        self.assertEqual(self._remote(ok, ref=("", "")), ([], []))

    def test_error_is_logged_and_not_ready(self):
        with mock.patch.object(ws.os.path, "realpath", side_effect=ValueError("x")), \
                mock.patch.object(ws, "diag_log") as log:
            self.assertEqual(self._check([REL]), [])
        self.assertEqual(log.call_args[0][0], "ready_check_failed")

    def test_forced_tour_and_tick_are_wired(self):
        self._touch(os.path.join(self.root, REL))
        sw.upsert_project("p", phase="planned")
        view = _v(cwd=self.root, last_activity=1.0, started_at=1.0)
        seen = []
        real = sw.review_items

        def spy(*a, **k):
            items = real(*a, **k)
            seen.append(items)
            return items
        with mock.patch.object(ws, "_collect_views", lambda *a, **k: [view]), \
                mock.patch.object(sw, "review_items", spy), \
                mock.patch.object(ws, "brain_start", lambda cfg: {"ok": False, "error": "no brain here"}):
            ws.run_tour(force=True)
        self.assertIn(REL, " ".join(seen[0][0]["contradictions"]))

        class Stop(Exception):
            pass
        got = {}

        def plan(*a, **k):
            got.update(k)
            raise Stop()
        with mock.patch.object(ws, "_collect_views", lambda *a, **k: [view]), mock.patch.object(sw, "plan_tick", plan):
            ws.tick_once("manual")
        self.assertEqual(got["ready_check"](view, [REL]), [REL])


if __name__ == "__main__":
    unittest.main()
