"""review.py saf çekirdek testleri: ağ/süreç yok; yollar geçici dizine yönlendirilir."""
import dataclasses
import os
import sys
import json
import tempfile
import time
import unittest
from types import SimpleNamespace as NS
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import review as rv  # noqa: E402
from claudeops import settings  # noqa: E402
from claudeops import steward as sw  # noqa: E402

NOW = 1_800_000_000.0
DAY = 86400.0
T1 = rv.ReviewTarget("agy", "gemini-3-flash", "gemini-3-flash")
T2 = rv.ReviewTarget("evren", "glm/4.6", "glm-4.6")
TS = [T1, T2]


def done(at, status="done"):
    return {"status": status, "started_at": at - 60, "finished_at": at, "attempts": 1}


def pool(*names):
    return {"projects": {n: {"enabled": True, "source": "auto", "added_at": 1, "removed_at": None} for n in names}}


def hist(**pairs):
    return {"version": 1, "pairs": pairs, "runs": []}


class TestSlugTargets(unittest.TestCase):
    def test_slug(self):
        self.assertEqual(rv.slug_model("glm/4.6"), "glm-4.6")
        self.assertEqual(rv.slug_model("../../etc/passwd"), "etc-passwd")
        self.assertEqual(rv.slug_model("a b//c"), "a-b-c")
        self.assertEqual(rv.slug_model(""), "model")
        self.assertEqual(rv.slug_model(".."), "model")

    def test_targets_all_and_filtered(self):
        cfg = sw.Config()
        t = rv.targets_from_config(cfg, ["a", "b"], ["x/y"])
        self.assertEqual([(x.mode, x.model, x.slug) for x in t], [("agy", "a", "a"), ("agy", "b", "b"), ("evren", "x/y", "x-y")])
        cfg.review_agy_models = "b, nope"
        cfg.review_evren_models = "x/y,x/y"
        t = rv.targets_from_config(cfg, ["a", "b"], ["x/y"])
        self.assertEqual([x.key for x in t], ["agy/b", "evren/x-y"])

    def test_claude_mode_opt_in(self):
        cfg = sw.Config()
        self.assertEqual([x.mode for x in rv.targets_from_config(cfg, [], [])], [])    # varsayılan KAPALI
        cfg.review_claude_models = "claude-haiku-5-5, claude-haiku-5-5"
        t = rv.targets_from_config(cfg, [], [])
        self.assertEqual([(x.mode, x.model, x.key) for x in t], [("claude", "claude-haiku-5-5", "claude/claude-haiku-5-5")])
        cfg.review_codex_models = "gpt-6-luna"
        self.assertEqual([x.key for x in rv.targets_from_config(cfg, [], [])], ["claude/claude-haiku-5-5", "codex/gpt-6-luna"])


class TestPlanner(unittest.TestCase):
    def test_complete_window(self):
        h = hist(**{"p|agy/gemini-3-flash": done(NOW - DAY), "p|evren/glm-4.6": done(NOW - 2 * DAY)})
        self.assertTrue(rv.project_complete(h, "p", TS, NOW))
        h["pairs"]["p|evren/glm-4.6"] = done(NOW - 31 * DAY)
        self.assertFalse(rv.project_complete(h, "p", TS, NOW))
        h["pairs"]["p|evren/glm-4.6"] = done(NOW - DAY, "partial")
        self.assertFalse(rv.project_complete(h, "p", TS, NOW))
        self.assertFalse(rv.project_complete(h, "p", [], NOW))

    def test_skip_pairs_drops_only_that_pair_not_the_project(self):
        p = pool("remote1")
        h = hist()
        first = rv.next_review(p, h, TS, NOW)
        self.assertEqual(first[0], "remote1")
        other = T2 if first[1] is T1 else T1
        nxt = rv.next_review(p, h, TS, NOW, skip_pairs=[rv.pair_key("remote1", first[1])])
        self.assertEqual(nxt, ("remote1", other))                       # proje atlanmaz, kalan hedef sürer
        both = [rv.pair_key("remote1", T1), rv.pair_key("remote1", T2)]
        self.assertIsNone(rv.next_review(p, h, TS, NOW, skip_pairs=both))

    def test_focus_project_goes_first(self):
        h = hist(**{"half|agy/gemini-3-flash": done(NOW - DAY)})          # half: yarım, normalde ilk
        p = pool("half", "never", "older")
        self.assertEqual(rv.next_review(p, h, TS, NOW)[0], "half")
        p["projects"]["never"]["focus"] = True
        self.assertEqual(rv.next_review(p, h, TS, NOW)[0], "never")      # odak öne geçer
        p["projects"]["never"]["enabled"] = False                        # kapalı odak sayılmaz
        self.assertEqual(rv.next_review(p, h, TS, NOW)[0], "half")
        self.assertEqual(rv.pool_focus(p), [])

    def test_order_partial_then_never_then_oldest(self):
        h = hist(**{
            "half|agy/gemini-3-flash": done(NOW - DAY),                       # yarım: evren eksik
            "old|agy/gemini-3-flash": done(NOW - 40 * DAY), "old|evren/glm-4.6": done(NOW - 40 * DAY),
            "older|agy/gemini-3-flash": done(NOW - 90 * DAY), "older|evren/glm-4.6": done(NOW - 90 * DAY),
        })
        p = pool("half", "never", "old", "older", "full")
        h["pairs"]["full|agy/gemini-3-flash"] = done(NOW - DAY)
        h["pairs"]["full|evren/glm-4.6"] = done(NOW - DAY)
        self.assertEqual(rv.next_review(p, h, TS, NOW), ("half", T2))
        h["pairs"]["half|evren/glm-4.6"] = done(NOW - DAY)
        self.assertEqual(rv.next_review(p, h, TS, NOW), ("never", T1))
        h["pairs"]["never|agy/gemini-3-flash"] = done(NOW - DAY)
        h["pairs"]["never|evren/glm-4.6"] = done(NOW - DAY)
        self.assertEqual(rv.next_review(p, h, TS, NOW), ("older", T1))

    def test_unchanged_head_is_not_reviewed_again_after_the_window(self):
        # TODO 2026-10-28 (21): değişmeyen projede pencere dolunca tam review yapılıyordu
        p = pool("a", "b")
        old = dict(done(NOW - 40 * DAY), head="abc1234")
        h = hist(**{"a|agy/gemini-3-flash": old, "a|evren/glm-4.6": dict(old),
                    "b|agy/gemini-3-flash": dict(old, head="zzz9999"), "b|evren/glm-4.6": dict(old, head="zzz9999")})
        self.assertEqual(rv.next_review(p, h, TS, NOW)[0], "a")                              # head_of yok: eski davranış
        heads = {"a": "abc1234", "b": "new5678"}
        self.assertEqual(rv.next_review(p, h, TS, NOW, head_of=heads.get), ("b", T1))        # a: aynı HEAD -> atla, b: değişmiş
        self.assertIsNone(rv.next_review(pool("a"), h, TS, NOW, head_of={"a": "abc1234"}.get))
        self.assertEqual(rv.next_review(pool("a"), h, TS, NOW, head_of=lambda pr: "")[0], "a")   # HEAD bilinmiyor: tam review
        bad = dict(old)
        bad["status"] = "partial"
        h2 = hist(**{"a|agy/gemini-3-flash": bad, "a|evren/glm-4.6": bad})
        self.assertEqual(rv.next_review(pool("a"), h2, TS, NOW, head_of={"a": "abc1234"}.get)[0], "a")   # yalnız `done` sayılır

    def test_busy_running_disabled_and_empty(self):
        p = pool("a", "b")
        self.assertEqual(rv.next_review(p, hist(), TS, NOW, busy_projects=["a"])[0], "b")
        h = hist(**{"a|agy/gemini-3-flash": {"status": "running", "started_at": NOW}})
        self.assertEqual(rv.next_review(p, h, TS, NOW)[0], "b")
        p["projects"]["b"]["enabled"] = False
        self.assertIsNone(rv.next_review(p, h, TS, NOW))
        self.assertIsNone(rv.next_review(pool("a"), hist(), [], NOW))
        p2 = pool("a")
        p2["projects"]["a"]["removed_at"] = 5
        self.assertIsNone(rv.next_review(p2, hist(), TS, NOW))

    def test_attempt_cap(self):
        bad = {"status": "error", "started_at": NOW - DAY, "attempts": 3}
        h = hist(**{"a|agy/gemini-3-flash": bad})
        self.assertEqual(rv.next_review(pool("a"), h, TS, NOW), ("a", T2))
        bad["attempts"] = 1
        self.assertEqual(rv.next_review(pool("a"), h, TS, NOW), ("a", T1))

    def test_evren_single_attempt_per_window(self):
        # Evren: 1 başarısız deneme pencere dolana dek yeterli; agy aynı durumda 1 denemeden sonra yeniden denenir
        ok_agy = done(NOW - 100)
        bad = {"status": "error", "started_at": NOW - 3600, "attempts": 1, "error": "timeout 20 dk"}
        h = hist(**{"a|agy/gemini-3-flash": ok_agy, "a|evren/glm-4.6": bad})
        self.assertIsNone(rv.next_review(pool("a"), h, TS, NOW))
        old = dict(bad, started_at=NOW - 31 * DAY)
        h2 = hist(**{"a|agy/gemini-3-flash": ok_agy, "a|evren/glm-4.6": old})
        self.assertEqual(rv.next_review(pool("a"), h2, TS, NOW), ("a", T2))
        # `partial` (zaman aşımı + kurtarılan yarım rapor) da aynı sınıra tabidir: her tick yeniden seçilmez
        part = {"status": "partial", "started_at": NOW - 3600, "finished_at": NOW - 3000, "attempts": 1}
        h3 = hist(**{"a|agy/gemini-3-flash": ok_agy, "a|evren/glm-4.6": part})
        self.assertIsNone(rv.next_review(pool("a"), h3, TS, NOW))
        h4 = hist(**{"a|agy/gemini-3-flash": dict(part, attempts=2)})
        self.assertEqual(rv.next_review(pool("a"), h4, TS, NOW), ("a", T1))       # agy: 3'e kadar yeniden denenir
        h5 = hist(**{"a|agy/gemini-3-flash": dict(part, attempts=3)})
        self.assertEqual(rv.next_review(pool("a"), h5, TS, NOW), ("a", T2))
        self.assertEqual(rv.max_attempts("evren"), 1)
        self.assertEqual(rv.max_attempts("claude"), rv.MAX_ATTEMPTS)


class TestUncountedAttempts(unittest.TestCase):
    """TBD#139: restart/iptal/spawn hatası Evren çiftini 30 gün kilitlemez; gerçek zaman aşımı kilitler."""

    def test_restart_cancel_spawn_do_not_consume_attempt(self):
        ok_agy = done(NOW - 100)
        for err in ("yeniden başlatma: koşu yarıda kaldı", "cancelled", "spawn: [Errno 2] no such file"):
            bad = {"status": "partial", "started_at": NOW - 3600, "attempts": 1, "error": err}
            h = hist(**{"a|agy/gemini-3-flash": ok_agy, "a|evren/glm-4.6": bad})
            self.assertEqual(rv.next_review(pool("a"), h, TS, NOW), ("a", T2), err)
        real = {"status": "partial", "started_at": NOW - 3600, "attempts": 1, "error": "timeout 20 dk"}
        h = hist(**{"a|agy/gemini-3-flash": ok_agy, "a|evren/glm-4.6": real})
        self.assertIsNone(rv.next_review(pool("a"), h, TS, NOW))

    def test_single_word_denetlenmemistir_is_not_incomplete(self):
        self.assertFalse(rv.report_incomplete("BULGU YOK\n\nNot: tests/ dizini denetlenmemiştir."))
        self.assertTrue(rv.report_incomplete("İnceleme tamamlanmadı: araç bütçesi tükendi."))


class TestPoolSync(unittest.TestCase):
    def test_sync(self):
        p0 = {"projects": {"man": {"enabled": True, "source": "manual", "added_at": 1, "removed_at": None},
                           "gone": {"enabled": True, "source": "auto", "added_at": 1, "removed_at": None}}}
        p1, ch = rv.pool_sync(p0, ["new", "man"], NOW)
        self.assertTrue(ch)
        self.assertEqual(p1["projects"]["new"]["source"], "auto")
        self.assertFalse(p1["projects"]["gone"]["enabled"])
        self.assertEqual(p1["projects"]["gone"]["removed_at"], NOW)
        self.assertTrue(p1["projects"]["man"]["enabled"])
        self.assertTrue(p0["projects"]["gone"]["enabled"])             # girdi değişmedi
        p2, ch2 = rv.pool_sync(p1, ["new", "man", "gone"], NOW + 1)     # geri geldi
        self.assertTrue(ch2 and p2["projects"]["gone"]["enabled"] and p2["projects"]["gone"]["removed_at"] is None)
        _, ch3 = rv.pool_sync(p2, ["new", "man", "gone"], NOW + 2)
        self.assertFalse(ch3)
        # elle kapatılmış auto kayıt (removed_at yok, enabled False) yeniden AÇILMAZ
        p2["projects"]["new"]["enabled"] = False
        p4, _ = rv.pool_sync(p2, ["new"], NOW + 3)
        self.assertFalse(p4["projects"]["new"]["enabled"])


MD = """intro
## R-1 | P1 | py/a.py:10 | Kilit eksik
Gövde bir.
```
## R-9 | P1 | x:1 | çit içi
```
satır
### R-2 | P3 | README.md | Eski belge
Gövde iki.
## R-1 | P2 | tekrar | yinelenen
# Sonuç
bitti
"""


class TestParse(unittest.TestCase):
    def test_findings(self):
        f = rv.parse_findings(MD)
        self.assertEqual([x["ref"] for x in f], ["R-1", "R-2"])
        self.assertEqual((f[0]["severity"], f[0]["where"], f[0]["title"]), ("P1", "py/a.py:10", "Kilit eksik"))
        self.assertIn("çit içi", f[0]["body"])
        self.assertTrue(f[0]["body"].startswith("Gövde bir."))
        self.assertEqual(f[1]["body"], "Gövde iki.")
        self.assertEqual(rv.parse_findings("BULGU YOK"), [])
        self.assertEqual(rv.parse_findings(""), [])

    def test_findings_relaxed_forms(self):
        md = ("## R-4 | P1 (kısmen doğrulandı) | deploy/a.yaml:10-12 + b.py:5 | Başlık | ile\ngövde\n"
              "## R-001 | P2 | nexus/status_ui.py:293\nAçıklama\n"
              "## R-5 | P3 [not] | x.py:1 | Üç\n"
              "## R-6 | P4 | x.py:1 | geçersiz\n")
        f = rv.parse_findings(md)
        self.assertEqual([x["ref"] for x in f], ["R-4", "R-001", "R-5"])
        self.assertEqual((f[0]["severity"], f[0]["where"], f[0]["title"]), ("P1", "deploy/a.yaml:10-12 + b.py:5", "Başlık | ile"))
        self.assertEqual((f[1]["severity"], f[1]["where"], f[1]["title"]), ("P2", "nexus/status_ui.py:293", "nexus/status_ui.py:293"))
        self.assertEqual(f[1]["body"], "Açıklama")
        self.assertEqual((f[2]["severity"], f[2]["where"], f[2]["title"]), ("P3", "x.py:1", "Üç"))

    def test_prompt(self):
        for lang in ("tr", "en"):
            p = rv.build_review_prompt("proj", "/w", lang)
            self.assertIn("CLAUDE.md", p)
            self.assertIn("R-1 | P2", p)
            self.assertIn("/w", p)
            self.assertIn("reviews/", p)
        self.assertEqual(len(rv.parse_findings("## R-1 | P2 | f:1 | t\ngövde")), 1)


class TestRedactLabel(unittest.TestCase):
    def test_redact(self):
        s = ("key sk-abcdefghijklmnop1234 and ghp_" + "a" * 24 + " Bearer abcdefghijklmnopqrstu\n"
             "token = hunter2hunter2\n-----BEGIN RSA PRIVATE KEY-----\nxx\n-----END RSA PRIVATE KEY-----\nnormal text")
        r = rv.redact_secrets(s)
        for leak in ("sk-abcdef", "ghp_aaaa", "abcdefghijklmnopqrstu", "hunter2", "xx\n-----END"):
            self.assertNotIn(leak, r)
        self.assertIn("normal text", r)
        self.assertIn("token = [REDACTED]", r)

    def test_agy_label(self):
        log = ("a\nPropagating selected model override model=x label=Gemini 3 Flash\n"
               "I Propagating selected model override id=1 label=gemini-3-flash\n")
        self.assertEqual(rv.agy_label_ok(log, "gemini-3-flash"), (True, "gemini-3-flash"))
        self.assertEqual(rv.agy_label_ok(log, "claude-opus"), (False, "gemini-3-flash"))
        self.assertEqual(rv.agy_label_ok("hiç yok", "m"), (False, ""))
        self.assertEqual(rv.agy_label_ok('Propagating selected model override label="Claude Sonnet 4"', "claude-sonnet-4")[0], True)

    def test_agy_label_alias_neon(self):
        """agy, gemini-4-neon-high için günlüğe `Gemini Neon (High)` yazar (sürüm numarası yok). Takma ad YALNIZ bu çifttir."""
        def log(label):
            return f'I Propagating selected model override to backend: label="{label}"\n'
        self.assertEqual(rv.agy_label_ok(log("Gemini Neon (High)"), "gemini-4-neon-high"), (True, "Gemini Neon (High)"))
        self.assertEqual(rv.agy_label_ok(log("Gemini Carbon (High)"), "gemini-4-carbon-high"), (True, "Gemini Carbon (High)"))
        for model, label in (("gemini-4-neon-medium", "Gemini Neon (High)"), ("gemini-4-neon-high", "Gemini Neon (Medium)"),
                             ("gemini-4-neon-high", "Gemini Neon"), ("gemini-5-neon-high", "Gemini Neon (High)"),
                             ("gemini-4-carbon-medium", "Gemini Carbon (High)"), ("gemini-4-argon-high", "Gemini Argon (High)"),
                             ("gemini-4-neon-high", "Gemini 3.8 Flash (High)")):
            self.assertEqual(rv.agy_label_ok(log(label), model), (False, label), (model, label))
        # sonuncu etiket kazanır: neon'dan sonra başka modele düşüş yine yakalanır
        self.assertEqual(rv.agy_label_ok(log("Gemini Neon (High)") + log("Gemini 3.8 Flash (High)"), "gemini-4-neon-high"),
                         (False, "Gemini 3.8 Flash (High)"))


class TestPathsAndStores(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp()
        p = mock.patch.object(sw, "STEWARD_DIR", self.d)
        p.start()
        self.addCleanup(p.stop)
        self.paths = sw.paths_for("reviewer")

    def test_paths(self):
        p = self.paths
        r = os.path.join(self.d, "stewards", "reviewer")
        self.assertEqual((p.reviews, p.review_pool, p.review_history, p.findings),
                         (os.path.join(r, "reviews"), os.path.join(r, "review_pool.json"),
                          os.path.join(r, "review_history.json"), os.path.join(r, "findings.json")))
        self.assertTrue(sw.valid_custom_id("reviewer"))

    def test_review_path(self):
        out = rv.review_path(self.paths.reviews, "my/proj", T2, 0)
        self.assertRegex(out, r"reviews/my-proj/evren/glm-4\.6/(\d{14})/\1\.md$")
        self.assertTrue(rv.review_path("/r", "p", T1, "20261022101500").endswith("/p/agy/gemini-3-flash/20261022101500/20261022101500.md"))

    def test_history_and_pool_roundtrip(self):
        self.assertEqual(rv.load_pool(self.paths), {"projects": {}})
        rv.save_pool(self.paths, pool("a"))
        self.assertEqual(rv.pool_enabled(rv.load_pool(self.paths)), ["a"])
        r = rv.update_pair(self.paths, "a", T1, status="running", started_at=NOW)
        self.assertEqual(r["attempts"], 1)
        r = rv.update_pair(self.paths, "a", T1, status="running", started_at=NOW)
        self.assertEqual(r["attempts"], 2)
        rv.update_pair(self.paths, "a", T1, status="done", finished_at=NOW, file="f.md")
        h = rv.load_history(self.paths)
        self.assertEqual(h["pairs"]["a|agy/gemini-3-flash"]["status"], "done")
        self.assertEqual(len(h["runs"]), 1)
        # R-4: done sonrası yeni pencerede deneme sayacı 1'den başlar
        r = rv.update_pair(self.paths, "a", T1, status="running", started_at=NOW + 40 * DAY)
        self.assertEqual(r["attempts"], 1)
        with self.assertRaises(ValueError):
            rv.update_pair(self.paths, "a", T1, status="bogus")
        n = len(rv.load_history(self.paths)["runs"])
        rv.update_pair(self.paths, "a", T1, status="limit", finished_at=NOW)      # limit koşusu da geçmişe düşer
        self.assertEqual(rv.load_history(self.paths)["runs"][-1]["status"], "limit")
        self.assertEqual(len(rv.load_history(self.paths)["runs"]), min(n + 1, rv.HISTORY_RUNS_MAX))
        for i in range(250):
            rv.update_pair(self.paths, "a", T1, status="error", finished_at=NOW + i)
        self.assertEqual(len(rv.load_history(self.paths)["runs"]), rv.HISTORY_RUNS_MAX)

    def test_running_without_started_at_does_not_carry_old_window_attempts(self):
        rv.update_pair(self.paths, "a", T1, status="error", started_at=time.time() - 40 * 86400, finished_at=time.time() - 40 * 86400, attempts=3)
        r = rv.update_pair(self.paths, "a", T1, status="running")            # started_at verilmedi: şimdi sayılır, eski pencere taşınmaz
        self.assertEqual(r["attempts"], 1)

    def test_findings_store(self):
        f = rv.parse_findings(MD)
        rf = os.path.join(self.paths.reviews, "a", "agy", "m", "20261022101500.md")
        ids = rv.add_findings(self.paths, "a", rf, f)
        self.assertEqual(len(ids), 2)
        self.assertEqual(rv.add_findings(self.paths, "a", rf, f), [])
        data = rv.load_findings(self.paths)
        self.assertEqual(data[ids[0]]["state"], "new")
        self.assertIn(data[ids[0]]["state"], rv.FINDING_STATES)

    def test_findings_dedup_by_key(self):
        """TBD#137c: aynı (proje, dosya, normalize başlık) sonraki koşuda `dup` olur, eski fid `dup_of`; hatta yeni hatta döner."""
        f = rv.parse_findings(MD)
        r1 = os.path.join(self.paths.reviews, "a", "agy", "m", "20261022101500.md")
        r2 = os.path.join(self.paths.reviews, "a", "agy", "m", "20261023101500.md")
        ids = rv.add_findings(self.paths, "a", r1, f)
        shifted = [dict(x, where=x["where"].split(":")[0] + ":999", title=x["title"].upper() + "!") for x in f]
        self.assertEqual(rv.add_findings(self.paths, "a", r2, shifted), [])      # yeni hat yok
        data = rv.load_findings(self.paths)
        dups = [r for r in data.values() if r["state"] == "dup"]
        self.assertEqual(sorted(r["dup_of"] for r in dups), sorted(ids))
        self.assertEqual(len(rv.add_findings(self.paths, "b", r2, shifted)), 2)   # başka proje tekilleşmez

    def test_dedup_canonical_prefers_live_over_refuted(self):
        """Aynı anahtarlı eski kayıtlardan biri `refuted` ise kanonik (dup_of) canlı olan olur, dict sırası belirleyici değil."""
        f = rv.parse_findings(MD)[:1]
        r1 = os.path.join(self.paths.reviews, "a", "agy", "m", "20261020101500.md")
        r2 = os.path.join(self.paths.reviews, "a", "agy", "m", "20261021101500.md")
        r3 = os.path.join(self.paths.reviews, "a", "agy", "m", "20261022101500.md")
        live = rv.add_findings(self.paths, "a", r1, f)[0]
        data = rv.load_findings(self.paths)
        refuted = dict(data[live], state="refuted", review_file=r2)
        rv.save_findings(self.paths, {"a:old:R-1": refuted, **data})      # refuted kayıt dict'te ÖNDE
        self.assertEqual(rv.add_findings(self.paths, "a", r3, f), [])
        dup = [r for r in rv.load_findings(self.paths).values() if r["state"] == "dup"]
        self.assertEqual([r["dup_of"] for r in dup], [live])

    def test_dedup_same_report_never_and_undup(self):
        """Aynı raporda aynı başlık/dosya ayrı satırlar = ayrı bulgular (tekilleşmez); yanlış dup `undup` ile geri döner."""
        r1 = os.path.join(self.paths.reviews, "a", "agy", "m", "20261101101500.md")
        r2 = os.path.join(self.paths.reviews, "a", "agy", "m", "20261102101500.md")
        two = [{"ref": "R-1", "severity": "P2", "where": "x.py:10", "title": "Eksik hata yönetimi", "body": "b1"},
               {"ref": "R-2", "severity": "P2", "where": "x.py:90", "title": "Eksik hata yönetimi", "body": "b2"}]
        self.assertEqual(len(rv.add_findings(self.paths, "a", r1, two)), 2)       # aynı rapor: ikisi de yeni
        later = rv.add_findings(self.paths, "a", r2, two[:1])
        self.assertEqual(later, [])                                               # başka rapor: tekrar
        data = rv.load_findings(self.paths)
        dup = [k for k, r in data.items() if r["state"] == "dup"]
        self.assertEqual(len(dup), 1)
        self.assertEqual(rv.decide_finding(self.paths, dup[0], "undup", NOW)["state"], "new")
        self.assertNotIn("dup_of", rv.load_findings(self.paths)[dup[0]])
        self.assertFalse(rv.decide_finding(self.paths, dup[0], "undup", NOW)["ok"])  # artık dup değil

    def test_findings_fid_collision_prefix_case_severity(self):
        """fid çakışması bulguyu düşürmez; `reviews2` öneki `reviews` altı sayılmaz; yol harf duyarlı; dup daha ağırsa asıl yükselir."""
        a = os.path.join(self.paths.reviews, "a", "x_y.md")
        b = os.path.join(self.paths.reviews, "a", "xy.md")                    # sıkıştırılmış ad aynı: "axy"
        one = [{"ref": "R-1", "severity": "P3", "where": "m.py:1", "title": "Birinci", "body": ""}]
        two = [{"ref": "R-1", "severity": "P3", "where": "m.py:2", "title": "İkinci", "body": ""}]
        self.assertEqual(len(rv.add_findings(self.paths, "a", a, one)), 1)
        self.assertEqual(len(rv.add_findings(self.paths, "a", b, two)), 1)    # düşmedi
        self.assertEqual(len(rv.load_findings(self.paths)), 2)
        self.assertNotEqual(rv.finding_key("a", "A.py:1", "t"), rv.finding_key("a", "a.py:1", "t"))
        c = os.path.join(self.paths.reviews, "a", "z.md")
        heavy = [{"ref": "R-1", "severity": "P1", "where": "m.py:1", "title": "birinci", "body": ""}]
        self.assertEqual(rv.add_findings(self.paths, "a", c, heavy), [])      # dup
        canon = [r for r in rv.load_findings(self.paths).values() if r["title"] == "Birinci"][0]
        self.assertEqual(canon["severity"], "P1")

    def test_finding_key_folds_turkish_case_and_accents(self):
        k = lambda t: rv.finding_key("a", "m.py:1", t)           # noqa: E731
        self.assertEqual(k("İşlem hatası"), k("işlem HATASI"))
        self.assertEqual(k("Işık sızıntısı"), k("ışık sızıntısı"))
        self.assertEqual(k("Şifre yönetimi"), k("sifre yonetimi"))
        self.assertNotEqual(k("Şifre yönetimi"), k("Şifre yedekleme"))

    def test_planner_survives_corrupt_history_numbers(self):
        self.assertEqual(rv._num("abc"), 0.0)
        self.assertEqual(rv._num(None), 0.0)
        self.assertEqual(rv._num("12.5"), 12.5)


class TestConfigRole(unittest.TestCase):
    def test_defaults_and_settings(self):
        c = sw.Config()
        self.assertEqual((c.role, c.review_timeout_minutes), ("steward", 45))
        d = tempfile.mkdtemp()
        sj = os.path.join(d, "settings.json")
        with mock.patch.object(settings, "SETTINGS_JSON", sj):
            import json
            with open(sj, "w") as f:
                json.dump({"stewards": {"reviewer": {"role": "reviewer", "review_agy_models": "a,b",
                                                     "review_timeout_minutes": "30"},
                                        "bozuk": {"role": "xx"}}}, f)
            cfg = settings.steward_config("reviewer")
            self.assertEqual((cfg.role, cfg.review_agy_models, cfg.review_timeout_minutes), ("reviewer", "a,b", 30))
            self.assertEqual(settings.steward_config("bozuk").role, "steward")
            self.assertEqual(settings.steward_config().role, "steward")




class TestClaudeArgv(unittest.TestCase):
    def test_claude_argv_read_only_and_prompt_first(self):
        from claudeops.commands import web_review as wr
        a = wr.claude_argv("/bin/claude", "claude-haiku-5-5", "low", "PROMPT")
        self.assertEqual(a[:4], ["/bin/claude", "-p", "PROMPT", "--model"])
        self.assertIn("--effort", a)
        self.assertLess(a.index("PROMPT"), a.index("--allowedTools"))     # değişken sayılı bayrak promptu yutmasın
        for forbidden in ("Edit", "Write", "NotebookEdit"):
            self.assertIn(forbidden, a[a.index("--disallowedTools"):])
            self.assertNotIn(forbidden, a[a.index("--allowedTools"):a.index("--disallowedTools")])
        self.assertNotIn("--dangerously-skip-permissions", a)
        self.assertEqual(wr.claude_argv("b", "m", "", "P").count("--effort"), 0)

    def test_claude_argv_denies_every_forbidden_path_at_tool_level(self):
        from claudeops import review as rv
        from claudeops.commands import web_review as wr
        a = wr.claude_argv("b", "m", "low", "P")
        denied = a[a.index("--disallowedTools"):]
        for p in rv.FORBIDDEN_PATHS:
            self.assertIn(f"Read(**/{p})", denied)
            self.assertIn(f"Bash(*{p}*)", denied)
        self.assertIn("Read(**/CLAUDE.md)", denied)
        self.assertIn("Bash(*CLAUDE.md*)", denied)


class TestCodexArgv(unittest.TestCase):
    def test_codex_argv_read_only(self):
        from claudeops.commands import web_review as wr
        a = wr.codex_argv("/bin/codex", "/w", "gpt-6-luna", "low", "PROMPT")
        self.assertEqual(a[:5], ["/bin/codex", "exec", "-s", "read-only", "--skip-git-repo-check"])
        self.assertEqual(a[-1], "PROMPT")
        self.assertIn("model_reasoning_effort=low", a)
        self.assertNotIn("workspace-write", a)
        self.assertNotIn("danger-full-access", a)
        self.assertEqual(wr.codex_argv("b", "/w", "m", "", "P").count("-c"), 0)


class TestCopilotMode(unittest.TestCase):
    def test_argv_read_only_and_prompt(self):
        from claudeops.commands import web_review as wr
        a = wr.copilot_argv("/b/copilot", "gemini-3.8-flash", "low", "PROMPT")
        self.assertEqual(a[:3], ["/b/copilot", "-p", "PROMPT"])
        self.assertIn("-s", a)
        self.assertEqual(a[a.index("--model") + 1], "gemini-3.8-flash")
        self.assertEqual(a[a.index("--reasoning-effort") + 1], "low")
        self.assertNotIn("--allow-all-tools", a)
        self.assertNotIn("--yolo", a)
        self.assertNotIn("--allow-all", a)
        self.assertNotIn("--allow-tool", a)
        denies = [a[i + 1] for i, x in enumerate(a) if x == "--deny-tool"]
        for must in ("write", "shell"):     # argümansız `shell` = her kabuk komutu (head/grep ile yasak yol okunamaz)
            self.assertIn(must, denies)
        self.assertEqual(wr.copilot_argv("b", "m", "", "P").count("--reasoning-effort"), 0)

    def test_targets_and_effort_path(self):
        cfg = NS(review_agy_models="", review_evren_models="", review_claude_models="", review_codex_models="",
                 review_copilot_models="gemini-3.8-flash,gpt-5.4-mini", review_copilot_effort="low")
        ts = rv.targets_from_config(cfg, [], [])
        self.assertEqual([t.key for t in ts], ["copilot/gemini-3.8-flash", "copilot/gpt-5.4-mini"])
        self.assertIn("copilot", rv.MODES)
        self.assertEqual(rv.effort_for(cfg, "copilot"), "low")
        self.assertEqual(rv.targets_from_config(NS(), [], []), [])                      # varsayılan KAPALI

    def test_monthly_quota_is_a_limit(self):
        self.assertTrue(rv.is_daily_limit("You have exceeded your monthly quota (Request ID: X)"))


class TestRequeueStaleVerify(unittest.TestCase):
    """TODO 2026-10-28 (21): oturum doğrulaması cevapsız kalırsa bulgu sonsuza dek `verify_sent` kalmasın."""

    def _f(self, **kw):
        return {"a": dict({"state": "verify_sent", "verify_sent_at": 1000.0}, **kw)}

    def test_stale_goes_back_then_gives_up(self):
        d = self._f()
        self.assertEqual(rv.requeue_stale_verify(d, 1000.0 + 60), [])                       # taze: dokunulmaz
        t = 1000.0 + rv.VERIFY_REQUEUE_SECONDS + 1
        self.assertEqual(rv.requeue_stale_verify(d, t), ["a"])
        self.assertEqual((d["a"]["state"], d["a"]["verify_tries"]), ("new", 1))
        d["a"].update(state="verify_sent", verify_sent_at=1000.0, verify_tries=rv.VERIFY_MAX_TRIES - 1)
        rv.requeue_stale_verify(d, t)
        self.assertEqual(d["a"]["state"], "unclear")                                         # hak bitti: elle bakılır

    def test_self_verify_and_other_states_untouched(self):
        d = {"a": {"state": "verify_sent", "verify_sent_at": 1.0, "verify_session": "self"},
             "b": {"state": "approved", "verify_sent_at": 1.0}}
        self.assertEqual(rv.requeue_stale_verify(d, 10 ** 9), [])


class TestUsageSummary(unittest.TestCase):
    """TODO 2026-10-28 (21): `.usage.jsonl` yazılıyordu ama tüketicisi yoktu: koşu başına maliyet cevapsızdı."""

    def test_sums_per_project_and_target(self):
        import json as _j
        import tempfile
        root = tempfile.mkdtemp()

        def w(rel, rows):
            p = os.path.join(root, rel)
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p, "w") as f:
                for r in rows:
                    f.write((r if isinstance(r, str) else _j.dumps(r)) + "\n")
        req = lambda pt, ct: {"event": "request", "seconds": 2.0, "usage": {"prompt_tokens": pt, "completion_tokens": ct, "reasoning_tokens": 1, "cached_tokens": 5}}  # noqa: E731
        w("a/evren/m1/default/1/1.usage.jsonl", [{"event": "open"}, req(100, 10), "bozuk satır", req(50, 5)])
        w("a/evren/m1/default/2/2.usage.jsonl", [req(10, 1)])
        w("b/agy/m2/default/3/3.usage.jsonl", [req(7, 7)])
        rows = rv.usage_summary(root)
        self.assertEqual([(r["project"], r["target"]) for r in rows], [("a", "evren/m1"), ("b", "agy/m2")])
        a = rows[0]
        self.assertEqual((a["runs"], a["requests"], a["prompt_tokens"], a["completion_tokens"], a["reasoning_tokens"], a["cached_tokens"]),
                         (2, 3, 160, 16, 3, 15))
        self.assertEqual(a["seconds"], 6.0)
        self.assertEqual([r["project"] for r in rv.usage_summary(root, "b")], ["b"])
        self.assertEqual(rv.usage_summary(os.path.join(root, "yok")), [])


class TestRedactLeaks(unittest.TestCase):
    """TODO 2026-10-28 (21) redact_secrets kaçakları: tırnaklı/kaçışlı anahtar, DB_PASS, --password, AIza/glpat/JWT/ntfy."""

    def test_leaks_closed(self):
        jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcdefghijkl"
        for t, secret in (('"password": "x1234567"', "x1234567"), ('{\\"api_key\\": \\"abcdefgh12\\"}', "abcdefgh12"),
                          ("export DB_PASS=abcdefgh1", "abcdefgh1"), ("db_password=abcdefgh1", "abcdefgh1"),
                          ("run --password hunter2x now", "hunter2x"), ("k=AIza" + "a" * 35, "AIza"),
                          ("glpat-" + "a" * 20, "glpat-"), (jwt, "eyJzdWIi"), ("tk_" + "a" * 20, "tk_a")):
            self.assertNotIn(secret, rv.redact_secrets(t), t)

    def test_plain_text_untouched(self):
        self.assertEqual(rv.redact_secrets("tokens are 12345678 many"), "tokens are 12345678 many")


class TestDsnRedact(unittest.TestCase):
    def test_dsn_password_masked_and_learned(self):
        t = rv.redact_secrets("DSN postgresql://u:hunter22@h:5/db ok")
        self.assertNotIn("hunter22", t)
        self.assertIn("postgresql://u:[REDACTED]@h:5/db", t)
        self.assertEqual(rv.dsn_passwords("x postgresql://u:hunter22@h/db"), ["hunter22"])
        self.assertNotIn("hunter22", rv.redact_secrets('password "u:hunter22" burada', ["hunter22"]))
        self.assertEqual(rv.redact_secrets("http://example.com/a:b", []), "http://example.com/a:b")

    def test_redact_learns_dsn_password_from_same_text(self):
        t = rv.redact_secrets("postgresql://u:hunter22@h/db\nsonra düz: hunter22 yine hunter22")
        self.assertNotIn("hunter22", t)

    def test_iolog_learns_across_events(self):
        import tempfile, os, json
        from claudeops.commands import web_review as wr
        with tempfile.TemporaryDirectory() as d:
            lg = wr.IoLog(os.path.join(d, "a.io.jsonl"))
            lg.event("assistant", "dsn postgresql://v:s3cretpw@l:1/d")
            lg.event("assistant", "parola s3cretpw sızdı")
            lg.close()
            txt = open(os.path.join(d, "a.io.jsonl")).read()
            self.assertNotIn("s3cretpw", txt)


class TestEffortPairs(unittest.TestCase):
    def test_same_model_two_efforts_are_separate_pairs(self):
        class C:
            review_claude_models = "claude-haiku-5-5@low, claude-haiku-5-5@high, claude-sonnet-5-5"
            review_claude_effort = "medium"
        ts = rv.targets_from_config(C, [], [])
        self.assertEqual([x.key for x in ts], ["claude/claude-haiku-5-5@low", "claude/claude-haiku-5-5@high", "claude/claude-sonnet-5-5"])
        self.assertEqual({x.model for x in ts[:2]}, {"claude-haiku-5-5"})
        self.assertEqual(len({rv.pair_key("p", x) for x in ts}), 3)
        self.assertEqual(rv.effort_for(C, "claude", ts[0]), "low")
        self.assertEqual(rv.effort_for(C, "claude", ts[2]), "medium")
        self.assertTrue(rv.review_path("/r", "p", ts[1], "20261024101500", "high").endswith(
            "/p/claude/claude-haiku-5-5/high/20261024101500/20261024101500.md"))
        self.assertEqual(rv.split_spec("m@x"), ("m", "x"))
        # çok dosyalı koşu klasörü: rapor + yan dosyalar aynı `<ts>/` altında, `<ts>` öneki korunur
        md = rv.review_path("/r", "p", ts[1], "20261024101500", "high")
        self.assertEqual(rv.draft_path(md), os.path.join(os.path.dirname(md), "20261024101500.model.md"))
        self.assertEqual(rv.split_spec("m"), ("m", ""))



class TerminateReapsTest(unittest.TestCase):
    def test_wait_after_sigkill(self):
        from claudeops.commands import web_review as wr_
        calls = []

        class P:
            pid = None

            def wait(self, timeout=None):
                calls.append(timeout)
                if len(calls) == 1:
                    raise subprocess.TimeoutExpired("x", timeout)
                return -9
        wr_._terminate(P(), 3.0)
        self.assertEqual(calls, [3.0, 5])


if __name__ == "__main__":
    unittest.main()


class TestReviewSmallFixes(unittest.TestCase):
    def test_report_incomplete_recognizes_parser_heading_forms(self):
        txt = "tool-call budget exhausted\n### R-1|P2|a.py:1|x\ngövde"
        self.assertEqual(len(rv.parse_findings(txt)), 1)
        self.assertFalse(rv.report_incomplete(txt))          # ayrıştırıcının gördüğü bulgu var: kapsam beyanı değil rapor

    def test_usage_summary_ignores_unreadable_file(self):
        with tempfile.TemporaryDirectory() as d:
            ok = os.path.join(d, "p", "evren", "m", "e", "20261101", "20261101.usage.jsonl")
            bad = os.path.join(d, "p", "evren", "m", "e", "20261102", "20261102.usage.jsonl")
            for f in (ok, bad):
                os.makedirs(os.path.dirname(f))
            with open(ok, "w") as f:
                f.write(json.dumps({"event": "request", "usage": {"prompt_tokens": 5}}) + "\n")
            os.symlink(os.path.join(d, "dangling"), bad)     # kırık symlink: açılamaz
            rows = rv.usage_summary(d)
            self.assertEqual(rows[0]["runs"], 1)


class TestDsnEdgeCases(unittest.TestCase):
    def test_uppercase_scheme_and_special_chars_in_password(self):
        for dsn, pw in (("POSTGRES://u:hunter22@h/db", "hunter22"), ("postgres://u:p@ss/word9@h:5/db", "p@ss/word9")):
            out = rv.redact_secrets("bağlan " + dsn + " ok")
            self.assertNotIn(pw, out)
            self.assertNotIn("word9", out)
            self.assertIn("[REDACTED]@h", out)
            self.assertEqual(rv.dsn_passwords(dsn), [pw])


class TestLearnedPasswordLength(unittest.TestCase):
    def test_short_learned_password_does_not_corrupt_text(self):
        t = "bağlan postgres://u:abc@h/db ve yol src/abc/labc.py içinde abc kelimesi"
        out = rv.redact_secrets(t)
        self.assertNotIn("u:abc@", out)                       # DSN her durumda maskelenir
        self.assertIn("src/abc/labc.py", out)                 # 3 karakterlik parola yol/sözcük içini bozmaz
        self.assertIn("içinde abc kelimesi", out)             # kısa (<4) parola düz metinde hiç maskelenmez (metni bozmasın)
        out2 = rv.redact_secrets("kullan sifre1 burada ve sifre1x ayrı", ["sifre1"])    # 6 kar.: yalnız bağımsız sözcük
        self.assertEqual(out2, "kullan [REDACTED] burada ve sifre1x ayrı")
        self.assertEqual(rv.redact_secrets("uzunparola123 ve xuzunparola123x", ["uzunparola123"]), "[REDACTED] ve x[REDACTED]x")


class ExportNoLocalPathTest(unittest.TestCase):
    def test_absolute_path_outside_root_is_shortened(self):
        row = {"id": "p:r:R-1", "severity": "P2", "where": "a.py:1", "title": "t",
               "review_file": "/home/fatihyuce/.claude/claudeops/steward/stewards/reviewer/reviews/cli/evren/m/x/r.md"}
        line = rv.export_lines([row], "/baska/kok")[0]
        self.assertNotIn("/home/fatihyuce", line)
        self.assertIn("m/x/r.md", line)
        self.assertNotIn("/home/", rv.export_lines([row], "")[0])
        under = dict(row, review_file="/kok/cli/evren/r.md")
        self.assertIn("(kaynak: cli/evren/r.md)", rv.export_lines([under], "/kok")[0])


class R10SubMigrationTest(unittest.TestCase):
    """R10 göçü: abonelik açıldıktan sonra başlayan sub'suz `claude/` çiftleri `-sub` anahtarına taşınır (Max kotası boşa gitmesin)."""

    def _hist(self):
        from claudeops import review as rv
        since = rv.R10_SUB_SINCE
        return rv, {"pairs": {
            "p|claude/claude-fable-5-2@low": {"status": "done", "started_at": since + 60},      # abonelikle koştu -> taşınır
            "p|claude/claude-fable-5-2@high": {"status": "done", "started_at": since - 3600},   # API ile koştu -> kalır
            "q|claude/claude-fable-5-2@low": {"status": "done", "started_at": since + 60},      # -sub ikizi var -> kalır
            "q|claude/claude-fable-5-2-sub@low": {"status": "done", "started_at": since + 7000},
            "p|agy/gemini-3.8-flash-medium": {"status": "done", "started_at": since + 60},      # claude değil -> kalır
        }, "runs": []}

    def test_moves_only_post_switch_claude_pairs(self):
        rv, h = self._hist()
        self.assertEqual(rv.migrate_r10_sub(h), 1)
        ks = set(h["pairs"])
        self.assertIn("p|claude/claude-fable-5-2-sub@low", ks)
        self.assertNotIn("p|claude/claude-fable-5-2@low", ks)
        self.assertIn("p|claude/claude-fable-5-2@high", ks)
        self.assertIn("q|claude/claude-fable-5-2@low", ks)
        self.assertIn("p|agy/gemini-3.8-flash-medium", ks)

    def test_idempotent(self):
        rv, h = self._hist()
        rv.migrate_r10_sub(h)
        snap = dict(h["pairs"])
        self.assertEqual(rv.migrate_r10_sub(h), 0)
        self.assertEqual(h["pairs"], snap)
