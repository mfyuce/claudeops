import os, sqlite3, sys, tempfile, unittest
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from claudeops import chat_dump as D


def _pb_varint(f, v):
    out = bytearray([f << 3]); 
    while True:
        b = v & 0x7F; v >>= 7
        out.append(b | (0x80 if v else 0))
        if not v:
            return bytes(out)


class DumpTest(unittest.TestCase):
    def test_pb_and_ts(self):
        msg = _pb_varint(1, 1790000000) + bytes([0x12, 5]) + b"hello"
        d = D.pb_decode(msg)
        self.assertEqual(d, [(1, 1790000000), (2, "hello")])
        self.assertEqual(D._first_ts(d), 1790000000)
        self.assertEqual(D._first_ts([(1, 5)]), None)

    def test_gemini_cwd(self):
        with tempfile.TemporaryDirectory() as t:
            c = sqlite3.connect(os.path.join(t, "s.db"))
            c.execute("create table steps(idx integer,step_type int,status int,metadata blob,step_payload blob,render_info blob)")
            path = b"/tmp/" + b"a" * 31                      # uzunluk 36 = "$" (yazdırılabilir)
            val = b"\n$" + path
            c.execute("insert into steps values(0,1,1,NULL,?,NULL)", (bytes([0x5a, len(val)]) + val,))
            self.assertEqual(D._gemini_cwd(c), path.decode())

    def test_gemini_summary_project(self):
        with tempfile.TemporaryDirectory() as t:
            os.makedirs(os.path.join(t, "conversations"))
            sdb = sqlite3.connect(os.path.join(t, "conversation_summaries.db"))
            sdb.execute("create table conversation_summaries(conversation_id text,title text,workspace_uris text,last_modified_time text)")
            sdb.execute("insert into conversation_summaries values('abc','Baslik','[\"file:///w/proj\"]','2026-07-01 10:00:00')")
            sdb.commit(); sdb.close()
            db = os.path.join(t, "conversations", "abc.db")
            c = sqlite3.connect(db)
            c.execute("create table steps(idx integer,step_type int,status int,metadata blob,step_payload blob,render_info blob)")
            c.execute("create table gen_metadata(idx integer,data blob,size int)")
            c.execute("insert into steps values(0,1,1,?,NULL,NULL)", (_pb_varint(1, 1790000000),))
            c.commit(); c.close()
            D._SUMM.clear()
            w = D.write_jsonl(D.dump_gemini(db), t, "gemini")
            self.assertTrue(all(x.startswith("gemini/w-proj/") for x in w), w)
            self.assertEqual(w, ["gemini/w-proj/2026-09-21/abc.jsonl"])     # oturum tek dosya: özet satırı last_modified gününe bölmez

    def test_summary_null_workspace(self):
        with tempfile.TemporaryDirectory() as t:
            os.makedirs(os.path.join(t, "conversations"))
            sdb = sqlite3.connect(os.path.join(t, "conversation_summaries.db"))
            sdb.execute("create table conversation_summaries(conversation_id text,title text,workspace_uris text,last_modified_time text)")
            sdb.execute("insert into conversation_summaries values('n1','T','null','2026-07-01 10:00:00')")
            sdb.execute("insert into conversation_summaries values('n2','T','[1]','2026-07-01 10:00:00')")
            sdb.commit(); sdb.close()
            D._SUMM.clear()
            self.assertEqual(D._summary(os.path.join(t, "conversations", "n1.db"))["project"], "")
            self.assertEqual(D._summary(os.path.join(t, "conversations", "n2.db"))["project"], "")

    def test_valid_day(self):
        self.assertEqual(D._valid_day("0000-00-00"), D.UNKNOWN)
        self.assertEqual(D._valid_day("0001-01-01"), D.UNKNOWN)
        self.assertEqual(D._valid_day("2026-11-05"), "2026-11-05")
        self.assertEqual(D._day(1e15), D.UNKNOWN)

    def test_gemini_and_codex(self):
        with tempfile.TemporaryDirectory() as t:
            g = os.path.join(t, "abc.db")
            c = sqlite3.connect(g)
            c.execute("create table steps(idx integer,step_type int,status int,metadata blob,step_payload blob,render_info blob)")
            c.execute("create table gen_metadata(idx integer,data blob,size int)")
            c.execute("insert into steps values(0,14,3,?,NULL,NULL)", (_pb_varint(1, 1790000000),))
            c.execute("insert into steps values(1,14,3,NULL,NULL,NULL)")
            c.commit(); c.close()
            w = D.write_jsonl(D.dump_gemini(g), t, "gemini")
            self.assertEqual(sorted(w), ["gemini/bilinmiyor/2026-09-21/abc.jsonl"])     # zaman damgasız adım oturum gününe katılır
            th, st = os.path.join(t, "th.db"), os.path.join(t, "st.db")
            sqlite3.connect(st).executescript("create table threads(id text,cwd text,title text);insert into threads values('T1','/x/y','t');")
            sqlite3.connect(th).executescript("create table thread_items(thread_id,turn_id,item_id,rollout_ordinal,created_at_ms,item_json,item_type);"
                                              "insert into thread_items values('T1','u','i',1,1790000000000,'{\"a\":1}','userMessage');")
            w = D.write_jsonl(D.dump_codex(th, st), t, "codex")
            self.assertEqual(w, ["codex/x-y/2026-09-21/T1.jsonl"])

    def test_stage_dumps_incremental(self):
        with tempfile.TemporaryDirectory() as t:
            conv = os.path.join(t, ".gemini", "antigravity", "conversations")
            os.makedirs(conv)
            c = sqlite3.connect(os.path.join(conv, "s1.db"))
            c.execute("create table steps(idx integer,step_type int,status int,metadata blob,step_payload blob,render_info blob)")
            c.execute("create table gen_metadata(idx integer,data blob,size int)")
            c.execute("insert into steps values(0,1,1,?,NULL,NULL)", (_pb_varint(1, 1790000000),))
            c.commit(); c.close()
            stamps, stage = {}, os.path.join(t, "stage")
            a = D.stage_dumps(stage, stamps, home=t)
            self.assertEqual((a["dumped"], a["files"], a["errors"]), (1, 1, []))
            f = os.path.join(stage, "gemini", "antigravity", "bilinmiyor", "2026-09-21", "s1.jsonl")
            self.assertTrue(os.path.exists(f))
            self.assertEqual(__import__("datetime").datetime.fromtimestamp(os.path.getmtime(f)).strftime("%F"), "2026-09-21")
            self.assertEqual(D.stage_dumps(stage, stamps, home=t)["skipped"], 1)

    def test_ingest_remote_archives(self):
        import io, tarfile
        with tempfile.TemporaryDirectory() as t:
            hd = os.path.join(t, "h1")
            os.makedirs(hd)
            with tarfile.open(os.path.join(hd, "a.tgz"), "w:gz") as tf:
                for name, data in ((".claude/projects/-p/s.jsonl", b"{}\n"), ("../evil.txt", b"x"), ("/abs.txt", b"x")):
                    ti = tarfile.TarInfo(name); ti.size = len(data)
                    tf.addfile(ti, io.BytesIO(data))
            r = D.ingest_remote_archives(t)
            self.assertEqual(r, {"h1": 1})
            self.assertTrue(os.path.exists(os.path.join(hd, "extract", ".claude/projects/-p/s.jsonl")))
            self.assertFalse(os.path.exists(os.path.join(t, "evil.txt")))
            self.assertEqual(D.ingest_remote_archives(t), {"h1": "atlandı"})

    def test_ingest_rejects_dangerous_members(self):
        import io, tarfile
        with tempfile.TemporaryDirectory() as t:
            hd = os.path.join(t, "h2")
            os.makedirs(hd)
            secret = os.path.join(t, "outside.txt")
            with tarfile.open(os.path.join(hd, "b.tgz"), "w:gz") as tf:
                for name, data in (("ok/a.jsonl", b"{}\n"), ("a/../../escape.txt", b"x"), ("..", b"x"), ("./../x2", b"x")):
                    ti = tarfile.TarInfo(name); ti.size = len(data)
                    tf.addfile(ti, io.BytesIO(data))
                sl = tarfile.TarInfo("link"); sl.type = tarfile.SYMTYPE; sl.linkname = secret
                tf.addfile(sl)
                hl = tarfile.TarInfo("hard"); hl.type = tarfile.LNKTYPE; hl.linkname = "ok/a.jsonl"
                tf.addfile(hl)
                dv = tarfile.TarInfo("dev"); dv.type = tarfile.CHRTYPE
                tf.addfile(dv)
            r = D.ingest_remote_archives(t)
            self.assertEqual(r, {"h2": 1})
            ex = os.path.join(hd, "extract")
            self.assertEqual(sorted(x for x in os.listdir(ex) if x != ".done"), ["ok"])
            self.assertFalse(os.path.lexists(os.path.join(ex, "link")))
            self.assertFalse(os.path.exists(os.path.join(t, "escape.txt")) or os.path.exists(os.path.join(hd, "escape.txt")))
            self.assertEqual(oct(os.stat(os.path.join(ex, "ok", "a.jsonl")).st_mode & 0o777), "0o600")

    def test_ingest_corrupt_archive(self):
        with tempfile.TemporaryDirectory() as t:
            hd = os.path.join(t, "h3")
            os.makedirs(hd)
            open(os.path.join(hd, "c.tgz"), "wb").write(b"bu bir tgz degil")
            r = D.ingest_remote_archives(t)
            self.assertTrue(str(r["h3"]).startswith("HATA"), r)
            self.assertFalse(os.path.exists(os.path.join(hd, "extract", ".done")))      # bozuk arşiv bir daha denenir


class SummaryCacheTest(unittest.TestCase):
    def test_cache_refreshes_when_file_changes(self):
        with tempfile.TemporaryDirectory() as t:
            os.makedirs(os.path.join(t, "conversations"))
            db = os.path.join(t, "conversations", "abc.db")
            path = os.path.join(t, "conversation_summaries.db")

            def put(title):
                c = sqlite3.connect(path)
                c.execute("create table if not exists conversation_summaries(conversation_id text,title text,workspace_uris text,last_modified_time text)")
                c.execute("delete from conversation_summaries")
                c.execute("insert into conversation_summaries values('abc',?,'[]','2026-07-01 10:00:00')", (title,))
                c.commit(); c.close()
            put("Bir")
            self.assertEqual(D._summary(db)["title"], "Bir")
            put("Iki, daha uzun baslik")
            self.assertEqual(D._summary(db)["title"], "Iki, daha uzun baslik")


class WalSigTest(unittest.TestCase):
    def test_sig_changes_when_only_wal_grows(self):
        import time
        with tempfile.TemporaryDirectory() as d:
            p = os.path.join(d, "t.sqlite")
            c = sqlite3.connect(p)
            c.execute("pragma journal_mode=wal")
            c.execute("pragma wal_autocheckpoint=0")
            c.execute("create table t(x)"); c.commit()
            time.sleep(1.1)
            a = D.db_sig(p)
            main = os.stat(p)
            c.execute("insert into t values(1)"); c.commit()
            self.assertEqual((main.st_size, int(main.st_mtime)), (os.stat(p).st_size, int(os.stat(p).st_mtime)))  # ana dosya aynı
            self.assertNotEqual(a, D.db_sig(p))                                                                   # ama imza değişti
            c.close()

class WriteJsonlPathSafetyTest(unittest.TestCase):
    def test_hostile_session_id_and_day_stay_inside_out_root(self):
        import tempfile
        from claudeops import chat_dump as cd
        base = os.path.realpath(tempfile.mkdtemp())
        out = os.path.join(base, "stage")
        os.makedirs(out)
        rows = iter([("/home/x/p", "../../escape", "/tmp/evil-abs", {"a": 1}),
                     ("/home/x/p", "2026-12-22", "../../../etc/x", {"a": 2})])
        written = cd.write_jsonl(rows, out, "codex")
        for rel in written:
            self.assertTrue(os.path.realpath(os.path.join(out, rel)).startswith(out + os.sep), rel)
        self.assertFalse(os.path.exists("/tmp/evil-abs.jsonl"))
        self.assertEqual(sorted(os.listdir(base)), ["stage"])          # stage dışına hiçbir şey yazılmadı



if __name__ == "__main__":
    unittest.main()


class PbTruncatedFixedTest(unittest.TestCase):
    def test_truncated_fixed32_64_returns_none(self):
        from claudeops import chat_dump as D
        self.assertIsNone(D.pb_decode(bytes([0x0D, 1, 2])))          # alan 1, wt 5, yalnız 2 bayt
        self.assertIsNone(D.pb_decode(bytes([0x09, 1, 2, 3])))       # alan 1, wt 1, yalnız 3 bayt
        self.assertEqual(D.pb_decode(bytes([0x0D, 1, 0, 0, 0])), [(1, 1)])


def test_ingest_bozuk_arsiv_saglam_extract_korunur(tmp_path):
    from claudeops import chat_dump
    hd = tmp_path / "h"
    (hd / "extract").mkdir(parents=True)
    (hd / "extract" / "keep.txt").write_text("sağlam")
    (hd / "a.tgz").write_bytes(b"bozuk degil gzip")
    out = chat_dump.ingest_remote_archives(str(tmp_path))
    assert str(out["h"]).startswith("HATA")
    assert (hd / "extract" / "keep.txt").read_text() == "sağlam"
    assert not (hd / "extract.new").exists()


def test_raw_to_remote_uzak_host_sqlite_dahil(tmp_path, monkeypatch):
    import subprocess
    home = tmp_path
    ex = home / ".claude/claudeops/backups/chat-mirror/node_b/extract"
    (ex / ".codex").mkdir(parents=True)
    (ex / ".gemini").mkdir(parents=True)
    calls = []
    monkeypatch.setattr(subprocess, "run", lambda cmd, **k: calls.append(cmd) or subprocess.CompletedProcess(cmd, 0, "", ""))
    assert D.raw_to_remote("gd:raw", home=str(home)) == ""
    dests = [c[c.index("--transfers") + 3] for c in calls]
    assert any(d.endswith("/node_b/codex") for d in dests) and any(d.endswith("/node_b/gemini") for d in dests)


def test_merge_stage_ayni_boyut_farkli_icerik_mtime_ilerler(tmp_path):
    stage, tmp = tmp_path / "stage", tmp_path / "new"
    rel = os.path.join("codex", "p", "2026-11-01", "s.jsonl")
    for d in (stage, tmp):
        os.makedirs(d / "codex/p/2026-11-01")
    (stage / rel).write_text('{"a":"aaaa"}\n')
    old_t = os.stat(stage / rel).st_mtime
    (tmp / rel).write_text('{"a":"bbbb"}\n')               # aynı boyut, farklı içerik
    D._merge_stage(str(tmp), str(stage), [rel])
    assert (stage / rel).read_text() == '{"a":"bbbb"}\n'
    import datetime
    noon = datetime.datetime(2026, 11, 1, 12).timestamp()
    assert os.stat(stage / rel).st_mtime >= max(noon, old_t) + 0
    t1 = os.stat(stage / rel).st_mtime
    (tmp / rel).write_text('{"a":"bbbb"}\n')               # aynı içerik: mtime korunur
    D._merge_stage(str(tmp), str(stage), [rel])
    assert os.stat(stage / rel).st_mtime == t1
    (tmp / rel).write_text('{"a":"cccc"}\n')
    D._merge_stage(str(tmp), str(stage), [rel])
    assert os.stat(stage / rel).st_mtime == t1 + 1


def _mk_tgzs(hd, n, done_for=None):
    os.makedirs(hd / "extract", exist_ok=True)
    names = []
    for i in range(n):
        f = hd / f"h-chat-backup-2026110{i + 1}.tgz"
        f.write_bytes(b"x" * (i + 1))
        os.utime(f, (1000 + i, 1000 + i))
        names.append(f)
    if done_for is not None:
        f = names[done_for]
        (hd / "extract" / ".done").write_text(D._arch_stamp(str(f)))
    return names


def test_prune_kuru_calistirma_silmez_ve_listeler(tmp_path):
    hd = tmp_path / "h"
    names = _mk_tgzs(hd, 5, done_for=4)
    out = D.prune_remote_archives(str(tmp_path), keep=3, apply=False)
    assert [os.path.basename(p) for p, _ in out] == [names[0].name, names[1].name]
    assert all(f.exists() for f in names)


def test_prune_apply_yalniz_eskileri_siler(tmp_path):
    hd = tmp_path / "h"
    names = _mk_tgzs(hd, 5, done_for=4)
    D.prune_remote_archives(str(tmp_path), keep=3, apply=True)
    assert [f.exists() for f in names] == [False, False, True, True, True]


def test_prune_en_yeni_dogrulanmadiysa_dokunmaz(tmp_path):
    hd = tmp_path / "h"
    names = _mk_tgzs(hd, 5, done_for=3)               # .done en yeni olmayan arşivle eşleşiyor
    assert D.prune_remote_archives(str(tmp_path), keep=3, apply=True) == []
    assert all(f.exists() for f in names)
