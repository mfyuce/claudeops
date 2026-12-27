"""rsstew incelemesi 22 Ara 2026, Parça 4 (steward.py 1-3550) düzeltmelerinin testleri. Canlı tmux/CLI/ağ YOK.
Çalıştırma: python3 -m unittest discover -s py/tests"""
import dataclasses
import json
import os
import sys
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from steward_testlib import _Tmp  # noqa: E402
from claudeops import review_remote as rr, settings, steward as sw, steward_ask, tbd_questions  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

H = sw.MANUAL_HOLD_ASK_SECONDS
MANUAL = "p20261210"


def _fill(project="p"):
    """Projenin açık soru sınırını birbirine benzemeyen üç oturum sorusuyla doldurur; en yenisi döner."""
    for t in ("Kapak rengi mavi olsun mu?", "Dergi seçimi yapılsın mı?"):
        sw.add_question(project, t, source=project)
    return sw.add_question(project, "Telefon bağlantısı süreli olsun mu? (a) 7 gün (b) süresiz", source=project)


def _views():
    return [sw.SessionView(name=MANUAL, running=True, blueprint="p", busy=False)]


def _world(owned):
    return sw.World(sid="default", owners={"p": "default"}, owned=owned)


class EngineSourceTest(_Tmp):
    """P4-01: motorun kendi sorusu oturum sorusuyla hiçbir yönde birleşmez; `source` cevabın yolunu değiştirmez."""

    def setUp(self):
        super().setUp()
        sw.upsert_project("p", phase="planned", goal="g")

    def _adopt_ask(self):
        now = time.time()
        hold = {"p": {"since": now - H - 1, "session": MANUAL}}
        _, asks, _ = sw.manual_hold_step(hold, _views(), _world({"p": "p"}), sw.load_projects(), [], now)
        return asks[0]["text"]

    def _step(self):
        """Uygulayıcı: elle açılmış `MANUAL` oturumu çalışıyor, kayıtlı `p` kapalı."""
        now = time.time()
        with sw.steward_lock():
            st = sw.load_state()
            st["manual_hold"] = {"p": {"since": now - H - 1, "session": MANUAL, "asked": True}}
            sw.save_state(st)
        ws._maintain_manual_hold(_views(), sw.load_projects(), _world({"p": "p"}), None, "default", now, sw.Config())
        return (sw.load_state().get("owned") or {}).get("p")

    def test_adopt_ask_is_not_appended_to_a_session_question(self):
        main = _fill()
        q, how = sw.add_question_ex("p", self._adopt_ask(), source=sw.OWNED_ADOPT_SOURCE, options=["evet", "hayır"])
        self.assertEqual((how, q.source), ("new", sw.OWNED_ADOPT_SOURCE))
        got = sw.find_question(main.id)
        self.assertEqual((got.source, got.extra_texts), ("p", []))
        sw.answer_question(main.id, "evet, (a) 7 gün olsun", by="owner_panel")
        self.assertNotEqual(self._step(), MANUAL)                                   # ana soruya "evet" izleme onayı değil
        self.assertEqual([x.id for x in sw.undelivered_answers(sw.load_questions())], [main.id])
        sw.answer_question(q.id, "evet")
        self.assertEqual(self._step(), MANUAL)                                      # kendi cevabı eskisi gibi

    def test_session_question_is_not_appended_to_an_engine_question(self):
        for src, text in ((sw.OWNED_ADOPT_SOURCE, self._adopt_ask()), (rr.ASK_SOURCE, rr.ask_text("p", "h1")),
                          (sw.UPPER_MODEL_SOURCE, "p: fable high kullanılsın mı?"), ("job-red", "İş isteği gönderilmedi: tür yok"),
                          ("dry-report", "Ölçüm raporu hazır, açalım mı?")):
            with self.subTest(src):
                sw.save_questions([])
                _fill()
                e, _ = sw.add_question_ex("p", text, source=src)
                q, how = sw.add_question_ex("p", "Yazar sırası nasıl olacak acaba?", source="p20261212")
                got = sw.find_question(e.id)
                self.assertEqual((got.source, got.text, got.extra_texts), (src, text, []))
                self.assertEqual(how, "merged")                                     # sınır yalnız oturum sorularını sayar
                self.assertNotEqual(q.id, e.id)

    def test_engine_questions_do_not_use_up_the_cap(self):
        for i, src in enumerate(("job-red", "upper_model", sw.OWNED_ADOPT_SOURCE)):
            sw.add_question("p", self._adopt_ask() if src == sw.OWNED_ADOPT_SOURCE else f"motor sorusu {src}", source=src)
        self.assertEqual(sw.add_question_ex("p", "Kapak rengi mavi olsun mu?", source="p")[1], "new")

    def test_answer_does_not_cross_the_source_border(self):
        text = "p için `plan.md` ve `run.py` hazır, başlayalım mı?"
        a = sw.add_question("p", text, source="job-red")
        sw.answer_question(a.id, "bekle")
        self.assertEqual(sw.add_question_ex("p", text, source="p")[1], "new")

    def test_topic_match_does_not_cross_the_source_border(self):
        q, _ = sw.add_question_ex("p", "`plan.md` ile `run.py` ne olsun?", source="p")
        e, how = sw.add_question_ex("p", "`plan.md` ile `run.py` için iş isteği reddedildi, düzeltilsin mi?", source="job-red")
        self.assertEqual((how, sw.find_question(q.id).source), ("new", "p"))

    def test_reviewer_where_answer_reaches_the_project(self):
        _fill()
        q, _ = sw.add_question_ex("p", rr.ask_text("p", "h1"), source=rr.ASK_SOURCE, options=rr.OPTIONS)
        sw.add_question("p", "Yazar sırası nasıl olacak acaba?", source="p20261212")
        sw.answer_question(q.id, "Uzak")
        self.assertEqual(sw.load_projects()["p"].review_where, "remote")

    # eski kodun yanlış kaynakla KAYDETTİĞİ sorular (canlıda q20261208_162743_d912)

    def _stored(self, src, text="Telefon bağlantısı süreli olsun mu? (a) 7 gün (b) süresiz", **kw):
        q = sw.Question(id="q1", project="p", text=text, created_at=time.time() - 9e5, source=src, **kw)
        with open(sw.paths_for("default").questions, "w", encoding="utf-8") as f:
            json.dump([dataclasses.asdict(q)], f)
        return q

    def test_stored_session_question_with_adopt_source_is_a_session_question(self):
        for answer in ("evet, (a) 7 gün olsun", "a", "hayır"):
            with self.subTest(answer):
                st = sw.load_state()
                st["owned"] = {"p": "p"}
                sw.save_state(st)
                self._stored(sw.OWNED_ADOPT_SOURCE, extra_texts=[self._adopt_ask(), "Uygulamalar ayrı kökende mi olsun?"])
                sw.answer_question("q1", answer, by="owner_panel")
                self.assertEqual(self._step(), "p")                                 # elle açılmış oturum izlemeye alınmaz
                q = sw.find_question("q1")
                self.assertEqual((q.status, q.delivered_at, q.source), ("answered", 0.0, ""))
                v = sw.SessionView(name="p", running=True, blueprint="p", busy=False)
                acts, _ = sw.plan_tick([v], sw.load_projects(), {}, sw.Config(enabled=True), time.time(), [q], [])
                self.assertEqual([(a.kind, a.name) for a in acts if a.kind == "deliver_answer"], [("deliver_answer", "p")])

    def test_stored_adopt_ask_among_extras_is_split_with_its_own_source(self):
        ask = self._adopt_ask()
        self._stored(sw.OWNED_ADOPT_SOURCE, extra_texts=[ask, "Uygulamalar ayrı kökende mi olsun?", "Jeton yenilensin mi?"])
        sw.answer_question("q1", "a")
        got = {q.text: (q.source, q.extra_texts) for q in sw.open_questions()}
        self.assertEqual(got, {ask: (sw.OWNED_ADOPT_SOURCE, []), "Uygulamalar ayrı kökende mi olsun?": ("", ["Jeton yenilensin mi?"])})

    def test_stored_session_question_with_reviewer_source_is_a_session_question(self):
        for answer in ("hayır", "Uzak", "/tmp/x olsun"):
            with self.subTest(answer):
                self._stored(rr.ASK_SOURCE)
                sw.answer_question("q1", answer, by="owner_panel")
                self.assertEqual(sw.load_projects()["p"].review_where, "")
                self.assertEqual(sw.find_question("q1").delivered_at, 0.0)

    def test_stored_engine_questions_keep_their_source(self):
        for lang in ("tr", "en"):
            _, asks, _ = sw.manual_hold_step({"p": {"since": 1.0, "session": MANUAL}}, _views(), _world({"p": "p"}), sw.load_projects(),
                                             [], time.time(), lang)
            for src, text in ((sw.OWNED_ADOPT_SOURCE, asks[0]["text"]), (rr.ASK_SOURCE, rr.ask_text("p", "h1", lang)), ("job-red", "x")):
                self._stored(src, text)
                self.assertEqual(sw.load_questions()[0].source, src)

    def test_owner_sources_cover_the_engine_sources(self):
        self.assertEqual(steward_ask.OWNER_SOURCES, sw.ENGINE_ASK_SOURCES)
        self.assertLessEqual({rr.ASK_SOURCE, sw.OWNED_ADOPT_SOURCE, sw.UPPER_MODEL_SOURCE}, sw.ENGINE_ASK_SOURCES)


class AnsweredDuplicateTest(_Tmp):
    """P4-02: numarası/kodu farklı soru, cevaplanmış benzerinin cevabıyla kapanmaz."""

    def _again(self, first, second, answer="evet"):
        sw.save_questions([])
        q = sw.add_question("p", first, source="p")
        sw.answer_question(q.id, answer)
        return sw.add_question_ex("p", second, source="p")

    def test_other_number_or_file_is_a_new_question(self):
        for a, b in (("PR 12 birleştirilsin mi?", "PR 13 birleştirilsin mi?"),
                     ("Faz 2 verisini kalıcı silebilir miyim?", "Faz 3 verisini kalıcı silebilir miyim?"),
                     ("Bölüm 2.3 yayına alınsın mı?", "Bölüm 3.2 yayına alınsın mı?"),
                     ("`a.py` dosyasını birleştireyim mi?", "`b.py` dosyasını birleştireyim mi?"),
                     ("Yazım Opus high ile sürsün mü?", "Yazım Fable high ile sürsün mü?"),
                     ("TBD#12 için önerimi uygulayayım mı?", "TBD#13 için önerimi uygulayayım mı?")):
            with self.subTest(b):
                q, how = self._again(a, b)
                self.assertEqual((how, q.text, q.status), ("new", b, "open"))

    def test_same_tokens_but_other_action_is_a_new_question(self):
        b = "G8 bölümü Opus high ile bitti; eski kaynak klasörünü tamamen sileyim mi?"
        q, how = self._again("G8 bölümünü Opus high ile yazdım, commit edeyim mi?", b)
        self.assertEqual((how, q.text), ("new", b))

    def test_real_repeats_still_get_the_old_answer(self):
        for a, b in (("PR 12 testleri geçti, birleştirilsin mi?", "PR 12 testleri geçti, şimdi birleştirilsin mi?"),
                     ("Bölüm 3 yazılsın mı?", "Bölüm 3 yazılsın mı?"),
                     ("Taslakta 3 açık madde kaldı, hakem turuna gireyim mi?", "Taslakta 11 açık madde kaldı, hakem turuna gireyim mi?"),
                     ("Kalan işler G8 sentezi (Opus high), G8 yazımı. Sonra yazım için Fable high mı?",
                      "Bu oturumda yapılabilir iş kalmadı. Yeniden açılış sırası G8 için Opus high, ardından yazım için Fable high mı")):
            with self.subTest(b):
                self.assertEqual(self._again(a, b)[1], "reasked")

    def test_adoption_answer_is_not_reused_for_another_session(self):
        w = sw.World(sid="default", owners={"p": "default"}, owned={"p": "p"})
        asks = []
        for name in ("p20261210", "p20261211"):
            views = [sw.SessionView(name=name, running=True, blueprint="p", busy=False)]
            asks += sw.manual_hold_step({"p": {"since": 1.0, "session": name}}, views, w, {"p": sw.Project(name="p")}, [], time.time())[1]
        q = sw.add_question("p", asks[0]["text"], source=sw.OWNED_ADOPT_SOURCE)
        sw.answer_question(q.id, "evet")
        self.assertEqual(sw.add_question_ex("p", asks[1]["text"], source=sw.OWNED_ADOPT_SOURCE)[1], "new")


class MergedQuestionTest(_Tmp):
    """P4-03/04/05: konuyla birleşen açık soru."""

    A = "`plan.md` ve `run.py` için hangi yöntem olsun?"
    B = "`run.py` bitti; `plan.md` silinsin mi, yoksa arşive mi taşınsın?"

    def test_options_and_detail_follow_the_new_text(self):
        q = sw.add_question("p", self.A, source="p", options=["Yöntem A", "Yöntem B"], detail="eski detay")
        q2, how = sw.add_question_ex("p", self.B, source="p", options=["Sil", "Arşivle"], detail="yeni detay")
        self.assertEqual((q2.id, how), (q.id, "merged"))
        got = sw.find_question(q.id)
        self.assertEqual((got.text, got.options, got.detail), (self.B, ["Sil", "Arşivle"], "yeni detay"))
        self.assertEqual(got.prev_texts, [self.A + "\nSeçenekler: Yöntem A | Yöntem B\nDetay: eski detay"])
        self.assertEqual(sw.answer_question(q.id, "1").answer, "Sil")

    def test_free_text_rewording_drops_the_old_buttons(self):
        q = sw.add_question("p", self.A, source="p", options=["Yöntem A", "Yöntem B"])
        sw.add_question("p", self.B, source="p")
        self.assertEqual(sw.find_question(q.id).options, [])
        self.assertEqual(sw.answer_question(q.id, "1").answer, "1")

    def test_routine_marker_does_not_replace_the_owner_question(self):
        text = "TBD kararı: `plan.md` ve `run.py` silinsin mi? (a) sil (b) arşivle"
        q = sw.add_question("p", text, source="p", options=["sil", "arşivle"])
        q2, how = sw.add_question_ex("p", sw.BLOCKED_TEXT_PREFIX + "`plan.md` ve `run.py` kararını bekliyorum", source="p20261210",
                                     routine=True, detail="d")
        self.assertEqual((q2.id, how), (q.id, "merged"))
        got = sw.find_question(q.id)
        self.assertEqual((got.text, got.options, got.source, got.detail, got.prev_texts, got.routine, got.asked_again),
                         (text, ["sil", "arşivle"], "p", "", [], False, 1))

    def test_owner_question_still_replaces_a_routine_item(self):
        q = sw.add_question("p", self.A, source="p", routine=True)
        _, how = sw.add_question_ex("p", self.B, source="p")
        got = sw.find_question(q.id)
        self.assertEqual((how, got.text, got.routine), ("promoted", self.B, False))

    def _ask(self, text, **payload):
        """`ask_user` eylemi, gerçek uygulayıcıyla; giden telefon bildirimleri."""
        sent = []
        with mock.patch.object(ws, "_notify", lambda cfg, body: sent.append(body) or True):
            r = ws._apply(sw.Action("ask_user", "p", "STEWARD-ASK", {"text": text, "project": "p", **payload}), sw.Config(), {})
        return r, sent

    def test_new_text_wakes_a_deferred_question_once(self):
        q = sw.add_question("p", self.A, source="p")
        sw.answer_question(q.id, "sonra")
        now = time.time()
        self.assertEqual(sw.pending_digest_text(sw.load_questions(), now), "")
        r, sent = self._ask(self.B + " ACİL, yarın son gün")
        self.assertEqual((r["id"], r["notified"], len(sent)), (q.id, True, 1))
        self.assertIn("ACİL", sent[0])
        self.assertEqual(sw.find_question(q.id).deferred_until, 0.0)
        self.assertNotEqual(sw.pending_digest_text(sw.load_questions(), now), "")
        self.assertEqual(self._ask("`plan.md` ile `run.py` hâlâ karar bekliyor, ne yapayım?")[1], [])      # ikinci kez bildirilmez

    def test_same_question_or_routine_item_keeps_the_deferral(self):
        q = sw.add_question("p", "Hazır. `plan.md` ve `run.py` arşive taşınsın mı?", source="p")
        sw.answer_question(q.id, "sonra")
        for text, routine in (("Bekliyor. `plan.md` ve `run.py` arşive taşınsın mı?", False),
                              ("Takıldım: `plan.md` ile `run.py` için cevap yok", True)):
            _, sent = self._ask(text, routine=routine)
            self.assertEqual(sent, [], text)
            self.assertGreater(sw.find_question(q.id).deferred_until, time.time())

    def test_extra_wakes_a_deferred_question(self):
        q = _fill()
        sw.answer_question(q.id, "sonra")
        r, sent = self._ask("Yazar sırası bugün belirlensin mi?")
        self.assertEqual((r["id"], len(sent)), (q.id, 1))
        self.assertIn("+ Yazar sırası", sent[0])
        self.assertEqual(sw.find_question(q.id).deferred_until, 0.0)

    def test_panel_ask_notifies_when_a_deferred_question_wakes(self):
        q = sw.add_question("p", self.A, source="p")
        sw.mark_notified(q.id)
        sw.answer_question(q.id, "sonra")
        with mock.patch.object(ws, "_notify", lambda *a, **k: True):
            self.assertTrue(ws.http_ask({"project": "p", "text": self.B})["notified"])
            self.assertFalse(ws.http_ask({"project": "p", "text": self.B})["notified"])


class OptionAnswerTest(_Tmp):
    """P4-06: seçenek düğmesi/numarası yalnız ana soruyu cevaplar."""

    EXTRA = "37 GB sohbet aynası kalıcı silinsin mi?"

    def _combined(self):
        sw.save_questions([])
        for t in ("Kapak rengi mavi olsun mu?", "Dergi seçimi yapılsın mı?"):
            sw.add_question("p", t)
        q = sw.add_question("p", "Telefon bağlantısı süreli olsun mu?", options=["evet", "hayır"])
        self.assertEqual(sw.add_question_ex("p", self.EXTRA)[1], "merged")
        return q

    def test_button_number_and_letter_keep_the_extras_open(self):
        for ans in ("evet", "1", "EVET", "b"):
            with self.subTest(ans):
                q = self._combined()
                self.assertIn(sw.answer_question(q.id, ans).answer, ("evet", "hayır"))
                self.assertIn(self.EXTRA, [x.text for x in sw.open_questions()])

    def test_written_answer_still_closes_the_extras(self):
        q = self._combined()
        sw.answer_question(q.id, "evet, ikisi de")
        self.assertNotIn(self.EXTRA, [x.text for x in sw.open_questions()])


class LongAnswerTest(_Tmp):
    """P4-08: uzun sahip cevabı sessizce kesilmez."""

    LONG = "kural " * 500 + "SON KURAL: silme"

    def test_answer_is_kept_whole(self):
        for by, prefix in (("owner_panel", ""), ("cops", ""), ("brain", sw.BRAIN_ASK_PREFIX)):
            with self.subTest(by):
                q = sw.add_question("p", f"Ne yapalım {by}?")
                got = sw.answer_question(q.id, self.LONG, by=by, prefix=prefix)
                self.assertTrue(got.answer.endswith("SON KURAL: silme"))
                self.assertIn("SON KURAL: silme", sw.build_directive(sw.Project(name="p"), answer=got))

    def test_too_long_answer_is_refused_not_cut(self):
        q = sw.add_question("p", "Ne yapalım?")
        long = "x" * (sw._MAX_ANSWER_CHARS + 1)
        with self.assertRaises(ValueError):
            sw.answer_question(q.id, long)
        r = ws.http_answer({"id": q.id, "answer": long})
        self.assertFalse(r["ok"])
        self.assertIn("too long", r["error"])
        self.assertEqual(sw.find_question(q.id).status, "open")

    def test_phone_page_says_why(self):
        q = sw.add_question("p", "Ne yapalım?")
        code, body = ws.http_question_page(q.id, q.key, False, {"answer": "x" * (sw._MAX_ANSWER_CHARS + 1)})
        self.assertEqual(code, 400)
        self.assertIn("çok uzun", body)

    def test_file_lines_say_where_the_rest_is(self):
        for text, limit in ((sw.tbd_insert_answer("", "q1", "t", self.LONG, "d"), 1500), (sw.todo_insert_answer("", "q1", self.LONG, "d"), 600)):
            self.assertIn("… (tamamı: soru kaydı q1)", text)
            self.assertLess(len(text), limit + 200)
        t = sw.tbd_insert_answer("", "q1", "t", self.LONG, "d")
        self.assertIsNone(sw.tbd_insert_answer(t, "q1", "t", self.LONG, "d"))       # aynı cevap ikinci kez yazılmaz
        t = sw.todo_insert_answer("", "q1", self.LONG, "d")
        self.assertIsNone(sw.todo_insert_answer(t, "q1", self.LONG, "d"))
        self.assertNotIn("tamamı", sw.todo_insert_answer("", "q1", "kısa", "d"))


class ScanMarkersTest(unittest.TestCase):
    """P4-07: seçenekler, kod çiti ve satırda birden çok işaret."""

    def asks(self, text):
        return sw.scan_markers(text)["asks"]

    def test_choices_after_a_blank_line_or_a_question_mark(self):
        for text, want in (
                ("STEWARD-ASK: Hangisini seçelim:\n\n- (a) sil\n- (b) arşivle\n\nSTEWARD-NEXT: yok", "Hangisini seçelim: (a) sil (b) arşivle"),
                ("STEWARD-ASK: Hangisi olsun?\n(a) sil\n(b) arşivle", "Hangisi olsun? (a) sil (b) arşivle"),
                ("STEWARD-ASK: Hangisi olsun?\n\n1. sil\n\n2. arşivle\n\nBu kadar.", "Hangisi olsun? 1. sil 2. arşivle"),
                ("STEWARD-ASK: Seçenekler:\n\n- sil\n- arşivle", "Seçenekler: sil arşivle"),
                ("STEWARD-ASK: Hangisi?\n- **(a)** sil\n- **b)** arşivle", "Hangisi? (a)** sil b)** arşivle")):
            with self.subTest(text):
                self.assertEqual(self.asks(text), [want])

    def test_following_prose_is_not_swallowed(self):
        for text in ("STEWARD-ASK: Hangisi olsun?\n- TODO güncellendi\nTestler geçti.", "STEWARD-ASK: Hangisi olsun?\nTestler geçti (a) ve (b).",
                     "STEWARD-ASK: Hangisi olsun?\n\nTestler geçti.\n(a) x", "STEWARD-ASK: Hangisi olsun?\n---\n(a) x"):
            with self.subTest(text):
                self.assertEqual(self.asks(text), ["Hangisi olsun?"])
        self.assertEqual(self.asks("STEWARD-ASK: Şunu soruyorum:\n\nTestler geçti."), ["Şunu soruyorum:"])

    def test_detail_still_ends_at_a_blank_line(self):
        m = sw.scan_markers("STEWARD-ASK: x?\nSTEWARD-DETAIL: Durum\n- (a) sil\n\n- (b) y")
        self.assertEqual((m["asks"], m["details"]), (["x?"], ["Durum\n- (a) sil"]))

    def test_fences(self):
        for text in ("```tek satır```\nSTEWARD-ASK: x?", "````md\n```\nSTEWARD-ASK: örnek?\n```\n````\nSTEWARD-ASK: x?",
                     "```bash\nSTEWARD-ASK: örnek?\n```\nSTEWARD-ASK: x?", "```\n```bash\nSTEWARD-ASK: örnek?\n```\nSTEWARD-ASK: x?"):
            with self.subTest(text):
                self.assertEqual(self.asks(text), ["x?"])
        self.assertTrue(sw.scan_markers("```a```\nSTEWARD-DONE")["done"])
        self.assertEqual(self.asks("```STEWARD-ASK: örnek?```"), [])

    def test_leftmost_marker_wins(self):
        m = sw.scan_markers("STEWARD-ASK: size mi, yoksa STEWARD-ROUTINE: ile beyne mi sorayım?")
        self.assertEqual((m["asks"], m["routines"]), (["size mi, yoksa STEWARD-ROUTINE: ile beyne mi sorayım?"], []))
        m = sw.scan_markers("STEWARD-ROUTINE: sahibe STEWARD-ASK: ile mi sorayım?")
        self.assertEqual((m["asks"], len(m["routines"])), ([], 1))
        self.assertEqual(self.asks("STEWARD-NEXT: yok. STEWARD-ASK: hangisi?"), ["hangisi?"])


class SmallFixesTest(_Tmp):
    """P4-09..P4-15."""

    def test_do_not_wait_is_not_a_hold_answer(self):
        for a in ("Beklemeden başla, tam ızgara", "bekleme, devam et", "beklemeye gerek yok", "bekletme, gönder", "beklemesin, başlasın", "akşam yayınla",
                  "akşam yedekten sonra başlat"):
            self.assertIsNone(sw.HOLD_ANSWER_RE.search(a), a)
        for a in ("bekle", "beklesin", "beklet", "şimdilik beklemede kalsın", "akşam bakarım", "Akşama karar veririm", "okuduktan sonra", "yeniden sorma",
                  "bekliyoruz, bekle"):
            self.assertIsNotNone(sw.HOLD_ANSWER_RE.search(a), a)
        q = sw.add_question("p", "#7 `run.py` başlasın mı?")
        sw.answer_question(q.id, "Beklemeden başla, tam ızgara")
        self.assertEqual(sw.add_question_ex("p", "#7: `run.py` bitti, eski kopyaları silebilir miyim?")[1], "new")

    def test_tbd_number_is_a_topic_token(self):
        self.assertEqual(sw.topic_tokens("TBD#331 ve #12 için; a#7, T5 kararı"), {"#331", "#12", "t5"})
        q = sw.add_question("p", "TBD#331 için `plan.md` hazır, uygulansın mı?")
        q2, how = sw.add_question_ex("p", "`plan.md` bekliyor (TBD#331); hangi seçenekle ilerleyeyim?")
        self.assertEqual((q2.id, how), (q.id, "merged"))
        self.assertEqual(sw.add_question_ex("p", "`plan.md` bekliyor (TBD#332); hangisini seçeyim acaba?")[1], "new")

    def test_manual_tour_ignores_file_questions_like_the_engine(self):
        sw.upsert_project("p", phase="planned", goal="g")
        sw.save_questions([sw.Question(id="q1", project="p", text="[TOBEDECIDED TBD#1] x", created_at=1.0, source=sw.TBD_FILE_SOURCE + "TBD#1")])
        v = sw.SessionView(name="p", running=True, blueprint="p", busy=False, last_activity=time.time() - 9e5, started_at=time.time() - 9e5)
        with mock.patch.object(ws, "_collect_views", lambda cfg, **kw: [v]), mock.patch.object(ws, "_ready_check_of", lambda *a: None), \
                mock.patch.object(ws, "brain_start", lambda cfg: {"ok": False, "error": "madde var"}):
            r = ws.run_tour(cfg=sw.Config(), world=sw.World(sid="default", owners={"p": "default"}, owned={"p": "p"}))
        self.assertEqual(r["error"], "madde var")

    def test_mention_of_the_question_id_is_not_an_answer(self):
        t = sw.tbd_insert_answer("## #7 Kapak\nSoru kimliği: [q1]\nÖneri: a\n\n## #8 x\n", "q1", "t", "a", "d")
        self.assertIn("Öneri: a\n- Sahip cevabı (d, değnekçi) [q1] (soru: t): a\n\n## #8", t)
        self.assertIsNone(sw.tbd_insert_answer(t, "q1", "t", "a", "d"))
        for line in ("**KARAR 2026-12-05 [q1]: A. Uygulandı.**", "- KAPANDI 5 Ara [q1]", "- [x] ~~[q1] kapak~~"):
            self.assertIsNone(sw.tbd_insert_answer(line, "q1", "t", "a", "d"), line)

    def test_narrower_old_answer_is_replaced_session_note_is_not(self):
        for old, new, same in (("evet (yalnız staging)", "evet", False), ("evet - ama önce yedek", "evet", False), ("evet (YAPILDI abc)", "evet", True),
                               ("evet ✅", "evet", True), ("evet (22 Ara rsstew: tamam)", "evet", True), ("evet → 9bef9f1d", "evet", True)):
            with self.subTest(old):
                tbd = sw.tbd_insert_answer("", "q1", "t", old, "d")
                todo = sw.todo_insert_answer("", "q1", old, "d")
                got = sw.tbd_insert_answer(tbd, "q1", "t", new, "d"), sw.todo_insert_answer(todo, "q1", new, "d")
                if same:
                    self.assertEqual(got, (None, None))
                else:
                    self.assertTrue(got[0].rstrip().endswith("Sahip cevabı güncellendi (d, değnekçi) [q1]: evet"))
                    self.assertEqual(got[1], "- [ ] (sahip cevabı q1, d) evet\n")

    def test_decision_pending_heading_is_open(self):
        for h, n in (("KARAR BEKLİYOR: sunucu seçimi", 1), ("KARAR GEREKLİ: sunucu", 1), ("KARAR: a", 0), ("KARAR GEREKÇESİ yazıldı", 0), ("sunucu ✅", 0)):
            self.assertEqual(sw.count_open_tbd(f"## Açık\n### 5) {h}\n"), n, h)
            self.assertEqual(len(tbd_questions.open_items(f"## #5 {h}\nÖneri: a\n")), n, h)

    def test_removed_project_leaves_no_state_behind(self):
        for n in ("p", "p2"):
            sw.upsert_project(n, phase="planned", goal="g")
        q = sw.add_question("p", "Kapak rengi mavi olsun mu?")
        st = {"owned": {"p": "p20261210", "p2": "p2"}, "ho_pending": {"p20261210": 1.0, "p2": 2.0}, "ho_close": {"p20261210": "p"},
              "held_directives": {"p": [{"text": "eski"}], "p2": []}, "no_work_paused": {"p": {"at": 1.0}}, "manual_block": {"p": ["p1"]}, "last_tour": 5.0}
        sw.save_state(st)
        self.assertTrue(sw.remove_project("p"))
        self.assertFalse(sw.remove_project("p"))
        self.assertEqual(sw.load_state(), {"owned": {"p2": "p2"}, "ho_pending": {"p2": 2.0}, "ho_close": {}, "held_directives": {"p2": []},
                                           "manual_block": {"p": ["p1"]}, "last_tour": 5.0})
        self.assertEqual(([x.id for x in sw.open_questions()], list(sw.load_projects())), ([q.id], ["p2"]))

    def test_transient_read_error_does_not_empty_the_store(self):
        path = sw.paths_for("default").questions
        for t in ("Kapak rengi mavi olsun mu?", "Dergi seçimi yapılsın mı?"):
            sw.add_question("p", t)
        real = open

        def flaky(f, *a, **k):
            if f == path and not (a and "w" in a[0]):
                raise OSError(24, "EMFILE")
            return real(f, *a, **k)
        with mock.patch.object(sw, "open", flaky, create=True):
            self.assertEqual(sw.load_questions(), [])               # yalnız okuyan yol eskisi gibi
            with self.assertRaises(OSError):
                sw.add_question("p", "Yazar sırası nasıl olacak?")
        self.assertEqual(len(sw.load_questions()), 2)
        os.unlink(path)
        self.assertEqual(sw.add_question_ex("p", "Yazar sırası nasıl olacak?")[1], "new")

    def test_mention_of_the_question_id_is_not_a_changed_answer(self):
        cwd = os.path.join(self.dir.name, "p")
        os.makedirs(cwd)
        for name, text in (("TOBEDECIDED.md", "## #7 Kapak\nSoru kimliği: [q1]\n"), ("TODO.md", "- [ ] öteki\n")):
            with open(os.path.join(cwd, name), "w", encoding="utf-8") as f:
                f.write(text)
        sw.upsert_project("p", phase="planned", goal="g")
        q = sw.Question(id="q1", project="p", text="t", created_at=1.0, status="answered", answer="evet", answered_by="owner_panel")
        with mock.patch.object(ws, "_cwd_resolver", lambda: (lambda n: cwd)):
            self.assertEqual(ws._persist_owner_answer(q, "default"), {"tbd": "written", "todo": "skipped"})


if __name__ == "__main__":
    unittest.main()
