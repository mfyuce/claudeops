"""chat_backup: .db -> gün/oturum bazlı JSONL döküm (ham .db gdrive:chat-raw/'a gider, git'e girmez).
Codex: thread_items (+threads.cwd=proje). Gemini/agy: steps/gen_metadata protobuf BLOB'ları şemasız çözülür;
tarih = steps.metadata içindeki ilk makul unix-saniye alanı, bulunamazsa 'bilinmiyor'. Proje alanı doğrulanmadı -> 'bilinmiyor'."""
import json, os, re, shutil, sqlite3, tempfile, datetime
from typing import Any, Dict, Iterator, List, Optional, Tuple

from .sqlite_uri import ro_sqlite_uri

UNKNOWN = "bilinmiyor"


def _ro(path: str) -> sqlite3.Connection:
    return sqlite3.connect(ro_sqlite_uri(path), uri=True)


def _varint(b: bytes, i: int) -> Tuple[int, int]:
    n = s = 0
    while True:
        c = b[i]; i += 1
        n |= (c & 0x7F) << s; s += 7
        if not c & 0x80:
            return n, i


def pb_decode(b: bytes, depth: int = 0) -> Optional[List[Any]]:
    """Şemasız protobuf: [(alan, değer)]; çözülemezse None. Değer: int | str | list(iç mesaj) | 'hex:..'"""
    out: List[Any] = []
    i = 0
    try:
        while i < len(b):
            key, i = _varint(b, i)
            f, wt = key >> 3, key & 7
            if f == 0:
                return None
            if wt == 0:
                v, i = _varint(b, i)
            elif wt == 2:
                ln, i = _varint(b, i)
                raw = b[i:i + ln]
                if len(raw) != ln:
                    return None
                i += ln
                v = _bytes_val(raw, depth)
            elif wt in (1, 5):
                n = 8 if wt == 1 else 4
                if i + n > len(b):          # kesik sabit boyutlu alan: sessizce 0 ile doldurma
                    return None
                v = int.from_bytes(b[i:i + n], "little"); i += n
            else:
                return None
            out.append((f, v))
    except IndexError:
        return None
    return out


def _bytes_val(raw: bytes, depth: int) -> Any:
    try:
        t = raw.decode("utf-8")
        if t and all(c.isprintable() or c in "\n\r\t" for c in t):
            return t
    except UnicodeDecodeError:
        pass
    if depth < 8 and raw:
        sub = pb_decode(raw, depth + 1)
        if sub:
            return sub
    return "hex:" + raw[:64].hex() + ("…" if len(raw) > 64 else "")


def _jsonable(x: Any) -> Any:
    if isinstance(x, list):
        d: Dict[str, Any] = {}
        for f, v in x:
            d.setdefault(str(f), []).append(_jsonable(v))
        return {k: (v[0] if len(v) == 1 else v) for k, v in d.items()}
    return x


def _first_ts(x: Any) -> Optional[int]:
    """İç içe ilk makul unix-saniye (2015..2035)."""
    if isinstance(x, list):
        for _f, v in x:
            if isinstance(v, int) and 1420070400 <= v <= 2051222400:
                return v
            r = _first_ts(v) if isinstance(v, list) else None
            if r:
                return r
    return None


def _valid_day(d: str) -> str:
    """YYYY-MM-DD ve makul yıl (2015..2040) ise d, değilse 'bilinmiyor' (sıfır/boş tarihler 0000-00-00 gibi gelir)."""
    try:
        datetime.datetime.strptime(d, "%Y-%m-%d")
        return d if 2015 <= int(d[:4]) <= 2040 else UNKNOWN
    except (ValueError, TypeError):
        return UNKNOWN


def _day(ts: Optional[float]) -> str:
    try:
        return _valid_day(datetime.datetime.fromtimestamp(ts).strftime("%F")) if ts else UNKNOWN
    except (ValueError, OverflowError, OSError):
        return UNKNOWN


def dump_codex(thread_db: str, state_db: str) -> Iterator[Tuple[str, str, str, Dict[str, Any]]]:
    """(proje, gün, oturum, satır). Proje = threads.cwd."""
    st = _ro(state_db)
    meta = {r[0]: (r[1], r[2]) for r in st.execute("select id,cwd,title from threads")}
    c = _ro(thread_db)
    try:
        yield from _codex_rows(c, meta)
    finally:
        c.close()
        st.close()


def _codex_rows(c: sqlite3.Connection, meta: Dict[str, Any]) -> Iterator[Tuple[str, str, str, Dict[str, Any]]]:
    for tid, turn, iid, ordn, ms, js, typ in c.execute(
            "select thread_id,turn_id,item_id,rollout_ordinal,created_at_ms,item_json,item_type from thread_items order by thread_id,rollout_ordinal"):
        cwd, title = meta.get(tid, (UNKNOWN, ""))
        try:
            item = json.loads(js)
        except ValueError:
            item = js
        yield (cwd or UNKNOWN, _day(ms / 1000 if ms else None), tid,
               {"ordinal": ordn, "ts_ms": ms, "turn": turn, "item": iid, "type": typ, "title": title, "cwd": cwd, "data": item})


_CWD_RE = re.compile(r'"11": "\\n.(/(?:home|tmp|root)/[^"\\]+)"')


def _gemini_cwd(c: sqlite3.Connection) -> str:
    """Proje = ilk adımların payload'ındaki 11. alan (çalışma dizini); bulunamazsa 'bilinmiyor' (örnekte ~%40 bulunuyor)."""
    for (pl,) in c.execute("select step_payload from steps where step_payload is not null order by idx limit 15"):
        d = pb_decode(pl)
        if d:
            m = _CWD_RE.search(json.dumps(_jsonable(d), ensure_ascii=False))
            if m:
                return m.group(1)
    return UNKNOWN


_SUMM: Dict[str, Tuple[Any, Dict[str, Any]]] = {}   # sdb -> (mtime,boyut imzası, özet); dosya değişince yeniden okunur (uzun ömürlü servis)


def _summary(db: str) -> Dict[str, Any]:
    """conversation_summaries.db (konuşma dizininin kardeşi): workspace_uris -> proje, title, last_modified. Yoksa {}."""
    sdb = os.path.join(os.path.dirname(os.path.dirname(db)), "conversation_summaries.db")
    try:
        _st = os.stat(sdb)
        sig: Any = (_st.st_mtime_ns, _st.st_size)
    except OSError:
        sig = None
    try:                                     # WAL modunda yeni commit'ler yalnız -wal'ı büyütür
        _w = os.stat(sdb + "-wal")
        sig = (sig, _w.st_mtime_ns, _w.st_size)
    except OSError:
        pass
    if sdb not in _SUMM or _SUMM[sdb][0] != sig:
        m: Dict[str, Any] = {}
        sc = None
        failed = False
        try:
            sc = _ro(sdb)
            for cid, title, uris, lm in sc.execute("select conversation_id,title,workspace_uris,last_modified_time from conversation_summaries"):
                try:
                    u = next(iter(json.loads(uris or "[]") or []), "")
                except (ValueError, TypeError):      # "null", sayı vb. bozuk workspace_uris
                    u = ""
                u = u if isinstance(u, str) else ""
                m[cid] = {"project": u[7:] if u.startswith("file://") else u, "title": title or "", "last_modified": lm}
        except sqlite3.Error:
            failed = True                    # geçici hata (kilit/WAL): boş özet önbelleğe KİLİTLENMEZ, sonraki çağrıda yeniden denenir
        finally:
            if sc is not None:
                sc.close()
        if failed and sig is not None:
            return m.get(os.path.basename(db)[:-3], {})
        _SUMM[sdb] = (sig, m)
    return _SUMM[sdb][1].get(os.path.basename(db)[:-3], {})


def dump_gemini(db: str) -> Iterator[Tuple[str, str, str, Dict[str, Any]]]:
    sess = os.path.basename(db)[:-3]
    c = _ro(db)
    try:
        summ = _summary(db)
        proj = summ.get("project") or _gemini_cwd(c)      # önce özet tablosu (workspace_uris), yoksa payload alan 11
        sday = UNKNOWN                        # oturum günü = ilk zaman damgalı adım; özet/gen_metadata satırları oturumu bölmesin
        for (md0,) in c.execute("select metadata from steps order by idx"):
            d0 = _day(_first_ts(pb_decode(md0))) if md0 else UNKNOWN
            if d0 != UNKNOWN:
                sday = d0
                break
        if sday == UNKNOWN:
            sday = _valid_day(str(summ.get("last_modified") or "")[:10]) or UNKNOWN
        if summ:
            yield proj, sday, sess, {
                "summary": {"title": summ.get("title"), "workspace": summ.get("project"), "last_modified": summ.get("last_modified")}}
        for idx, stype, status, md, pl, ri in c.execute("select idx,step_type,status,metadata,step_payload,render_info from steps order by idx"):
            mdd = pb_decode(md) if md else None
            ts = _first_ts(mdd)
            pld = pb_decode(pl) if pl else None
            if pld and mdd:                       # payload alan 5, metadata'nın kopyası: yineleme (boyut)
                pld = [(f, v) for f, v in pld if not (f == 5 and v == mdd)]
            row = {"idx": idx, "step_type": stype, "status": status, "ts": ts,
                   "metadata": _jsonable(mdd) if mdd else None,
                   "payload": _jsonable(pld) if pld else (pl.hex()[:200] if pl else None)}
            d = _day(ts)
            yield proj, (sday if d == UNKNOWN else d), sess, row      # zaman damgasız adım oturumu 'bilinmiyor'a bölmesin
        for idx, data, _sz in c.execute("select idx,data,size from gen_metadata order by idx"):
            d = pb_decode(data) if data else None
            yield proj, sday, sess, {"gen_metadata_idx": idx, "data": _jsonable(d) if d else None}
    finally:
        c.close()


def write_jsonl(rows: Iterator[Tuple[str, str, str, Dict[str, Any]]], out_root: str, cli: str) -> List[str]:
    """<out_root>/<cli>/<proje-slug>/<gün>/<oturum>.jsonl; dönüş: yazılan göreli yollar. Dosya başına tek geçiş (append)."""
    written: Dict[str, None] = {}
    handles: Dict[str, Any] = {}
    cur = None
    try:
        for proj, day, sess, row in rows:
            if sess != cur:                       # satırlar oturum bazlı gruplu gelir; fd sınırı için öncekini kapat
                for h in handles.values():
                    h.close()
                handles.clear()
                cur = sess
            slug = re.sub(r"[^A-Za-z0-9._-]+", "-", proj).strip("-") or UNKNOWN
            safe = lambda x: re.sub(r"[^A-Za-z0-9._-]+", "-", str(x)).strip(".-") or UNKNOWN      # uzak arşivdeki kimlik/gün dosya yoluna girer (F9-1)
            rel = os.path.join(cli, slug, safe(day), safe(sess) + ".jsonl")
            if rel not in handles:
                p = os.path.join(out_root, rel)
                if not os.path.realpath(p).startswith(os.path.realpath(out_root) + os.sep):
                    continue                      # kök dışına çıkan yol yazılmaz
                os.makedirs(os.path.dirname(p), exist_ok=True)
                handles[rel] = open(p, "a" if rel in written else "w", encoding="utf-8")
                written[rel] = None
            handles[rel].write(json.dumps(row, ensure_ascii=False) + "\n")
    finally:
        for h in handles.values():
            h.close()
    return list(written)


# ------------------------------------------------------------------ periodic entegrasyonu
def _db_sources(home: str) -> List[Tuple[str, str, str]]:
    """(cli, alt, db yolu). Canlı önce; ayna yalnız canlıda olmayan (silinmiş) oturumlar için."""
    import glob
    mir = _mirror_root(home)
    out: List[Tuple[str, str, str]] = []
    seen = set()
    for base in (os.path.join(home, ".gemini"), os.path.join(mir, "gemini")):
        for p in sorted(glob.glob(os.path.join(base, "*", "conversations", "*.db"))):
            key = (os.path.basename(os.path.dirname(os.path.dirname(p))), os.path.basename(p))
            if key not in seen:
                seen.add(key)
                out.append(("gemini", key[0], p))
    for base in (_reviewer_root(home), os.path.join(mir, "reviewer", "agy")):     # reviewer agy_home*: alt = reviewer-<kök>-<alt>
        for p in sorted(glob.glob(os.path.join(base, "agy_home*", ".gemini", "*", "conversations", "*.db"))):
            parts = p.split(os.sep)
            alt = f"reviewer-{parts[-5]}-{parts[-3]}"
            if (alt, parts[-1]) not in seen:
                seen.add((alt, parts[-1]))
                out.append(("gemini", alt, p))
    for ex in sorted(glob.glob(os.path.join(mir, "*", "extract"))):          # uzak host (node_b, node_a): alt = <host>-<alt>
        rh = re.sub(r"[^A-Za-z0-9._-]+", "-", os.path.basename(os.path.dirname(ex)))
        for p in sorted(glob.glob(os.path.join(ex, ".gemini", "*", "conversations", "*.db"))):
            alt = f"{rh}-{os.path.basename(os.path.dirname(os.path.dirname(p)))}"
            out.append(("gemini", alt, p))
    for base in (os.path.join(home, ".codex"), os.path.join(mir, "codex")):
        th, st = os.path.join(base, "thread_history_1.sqlite"), os.path.join(base, "state_5.sqlite")
        if os.path.exists(th) and os.path.exists(st):
            out.append(("codex", "", th))
            break
    for ex in sorted(glob.glob(os.path.join(mir, "*", "extract"))):          # uzak host codex: alt = host (yerel döküm yoluyla çakışmaz)
        rh = re.sub(r"[^A-Za-z0-9._-]+", "-", os.path.basename(os.path.dirname(ex)))
        th, st = os.path.join(ex, ".codex", "thread_history_1.sqlite"), os.path.join(ex, ".codex", "state_5.sqlite")
        if os.path.exists(th) and os.path.exists(st):
            out.append(("codex", rh, th))
    return out


def _mirror_root(home: str) -> str:
    """Gerçek ev dizininde ayna = CLAUDEOPS_DIR/backups/chat-mirror (pull/ingest/prune ile aynı taban); test için verilen başka home'da home-göreli."""
    if os.path.abspath(home) == os.path.abspath(os.path.expanduser("~")):
        from .paths import CLAUDEOPS_DIR
        return os.path.join(str(CLAUDEOPS_DIR), "backups", "chat-mirror")
    return os.path.join(home, ".claude", "claudeops", "backups", "chat-mirror")


def _reviewer_root(home: str) -> str:
    """Reviewer kimliğinin kökü (agy_home* burada); `_mirror_root` ile aynı kural (test home'u home-göreli)."""
    if os.path.abspath(home) == os.path.abspath(os.path.expanduser("~")):
        from .chat_sources import REVIEWER_ROOT
        return str(REVIEWER_ROOT)
    return os.path.join(home, ".claude", "claudeops", "steward", "stewards", "reviewer")


def db_sig(p: str) -> str:
    """Değişiklik imzası: ana dosya + `-wal` (WAL modunda yeni commit'ler ana dosyaya yazılmaz, yalnız -wal büyür)."""
    s = os.stat(p)
    sig = f"{s.st_size}:{int(s.st_mtime)}"
    try:
        w = os.stat(p + "-wal")
        sig += f":w{w.st_size}:{int(w.st_mtime)}"
    except OSError:
        pass
    return sig


def _merge_stage(tmp: str, stage: str, rels: List[str]) -> None:
    """Yeni dökümü stage'e taşır. İçerik AYNIYSA eski dosya (mtime dahil) korunur; FARKLIYSA mtime = max(içerik günü öğlen, eski mtime + 1 sn):
    aynı boyutlu içerik değişimi de plan_chat_backup'ın (boyut+mtime) imzasında görünür ve mtime geriye gitmez (_regress)."""
    for rel in rels:
        new, old = os.path.join(tmp, rel), os.path.join(stage, rel)
        day = rel.split(os.sep)[-2]
        t = datetime.datetime.strptime(day, "%Y-%m-%d").replace(hour=12).timestamp() if _valid_day(day) != UNKNOWN else os.stat(new).st_mtime
        if os.path.exists(old):
            if _sha(old) == _sha(new):
                continue
            t = max(t, os.stat(old).st_mtime + 1)
        os.makedirs(os.path.dirname(old), exist_ok=True)
        os.utime(new, (t, t))
        os.replace(new, old)


def _sha(path: str) -> str:
    import hashlib
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def stage_dumps(stage: str, stamps: Dict[str, str], home: Optional[str] = None) -> Dict[str, Any]:
    """Değişen db'leri stage/<cli>/... altına JSONL döker; dosya mtime'ı = içerik günü (commit tarihi için). Hata db başına yutulur."""
    home = home or os.path.expanduser("~")
    st = {"dumped": 0, "skipped": 0, "errors": [], "files": 0}
    for cli, sub, p in _db_sources(home):
        try:
            s = os.stat(p)
        except OSError:
            continue
        sig = db_sig(p)
        if stamps.get(p) == sig:
            st["skipped"] += 1
            continue
        os.makedirs(stage, exist_ok=True)
        tmp = tempfile.mkdtemp(prefix=".stage-new-", dir=os.path.dirname(os.path.abspath(stage)))     # stage DIŞINDA: yarım iş yedeğe sızmaz
        try:
            if cli == "codex":
                rows = dump_codex(p, os.path.join(os.path.dirname(p), "state_5.sqlite"))
                rels = write_jsonl(rows, tmp, os.path.join("codex", sub) if sub else "codex")
            else:
                rels = write_jsonl(dump_gemini(p), tmp, os.path.join("gemini", sub))
            _merge_stage(tmp, stage, rels)
        except Exception as e:  # noqa: BLE001 — bozuk/kilitli db diğerlerini durdurmasın
            st["errors"].append(f"{p}: {type(e).__name__}: {e}"[:200])
            continue
        finally:
            shutil.rmtree(tmp, ignore_errors=True)
        stamps[p] = sig
        st["dumped"] += 1
        st["files"] += len(rels)
    return st


def _read(path: str) -> str:
    with open(path) as f:
        return f.read()


def raw_to_remote(remote: str, home: Optional[str] = None, timeout: int = 10800) -> str:
    """Ham .db/.sqlite -> rclone remote (git'e girmez). '' = ok, aksi hata metni."""
    import socket, subprocess
    home = home or os.path.expanduser("~")
    host = socket.gethostname()
    mir = _mirror_root(home)
    jobs = [(os.path.join(home, ".gemini"), "gemini", ["*/conversations/*.db", "*/conversations/*.db-wal", "*/conversation_summaries.db", "*/conversation_summaries.db-wal"]),
            (os.path.join(mir, "gemini"), "gemini", ["*/conversations/*.db", "*/conversations/*.db-wal", "*/conversation_summaries.db", "*/conversation_summaries.db-wal"]),
            (os.path.join(home, ".codex"), "codex", ["*.sqlite", "*.sqlite-wal"]),
            (os.path.join(mir, "codex"), "codex", ["*.sqlite", "*.sqlite-wal"])]
    import glob
    gem_inc = ["*/conversations/*.db", "*/conversations/*.db-wal", "*/conversation_summaries.db", "*/conversation_summaries.db-wal"]
    for ex in sorted(glob.glob(os.path.join(mir, "*", "extract"))):      # uzak host (node_b, node_a) ham sqlite'ları da gdrive'a
        rh = re.sub(r"[^A-Za-z0-9._-]+", "-", os.path.basename(os.path.dirname(ex)))
        jobs.append((os.path.join(ex, ".gemini"), f"{rh}/gemini", gem_inc))
        jobs.append((os.path.join(ex, ".codex"), f"{rh}/codex", ["*.sqlite", "*.sqlite-wal"]))
    for base in (_reviewer_root(home), os.path.join(mir, "reviewer", "agy")):
        for gd in sorted(glob.glob(os.path.join(base, "agy_home*", ".gemini"))):
            jobs.append((gd, f"reviewer/{os.path.basename(os.path.dirname(gd))}/gemini", gem_inc))
    for base in (os.path.join(home, ".copilot"), os.path.join(mir, "copilot")):       # copilot oturum db'si git'e girmez, yalnız buraya
        jobs.append((base, "copilot", ["/session-store.db", "/session-store.db-wal"]))
    errs = []
    for src, name, inc in jobs:
        if not os.path.isdir(src):
            continue
        cmd = ["rclone", "copy", "--update", "--transfers", "4", src, f"{remote.rstrip('/')}/{host}/{name}"]
        for i in inc:
            cmd += ["--include", i]
        try:
            r = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
            if r.returncode != 0:
                errs.append(f"{name}: rc={r.returncode} {r.stderr[-150:]}")
        except (OSError, subprocess.TimeoutExpired) as e:
            errs.append(f"{name}: {type(e).__name__}")
    return "; ".join(errs)


def _nonempty(path: str) -> bool:
    try:
        return os.stat(path).st_size > 0
    except OSError:
        return False


def _db_snapshot(src: str, out: str) -> str:
    """Yüklenecek dosya: SQLite ise `-wal` dahil tutarlı kopya (`out`), değilse `src`. Kopya alınamaz ve yanında dolu `-wal`/`-journal`
    varsa sqlite3.Error (yalnız ana dosya eksik yedek olurdu)."""
    try:
        with open(src, "rb") as f:
            head = f.read(20)
    except OSError:
        return src
    if not head.startswith(b"SQLite format 3\0"):
        return src
    if head[18:20] == b"\2\2" and not os.path.exists(src + "-wal"):      # WAL kipi, açık tutan yok: ana dosya tam; açmak yanına -shm bırakır
        return src
    a = b = None
    try:
        a = _ro(src)
        b = sqlite3.connect(out)
        a.backup(b)
        return out
    except sqlite3.Error:
        if _nonempty(src + "-wal") or _nonempty(src + "-journal"):
            raise
        return src
    finally:
        for c in (a, b):
            if c is not None:
                c.close()


def upload_files(remote: str, files: List[Tuple[str, str]], timeout: int = 3600) -> Dict[str, str]:
    """Repoya girmeyen veritabanları: `<remote>/<host>/repo-disi/<repo içi hedef yol>`. Dönüş: {yüklenemeyen kaynak: hata}."""
    import socket, subprocess
    base = f"{remote.rstrip('/')}/{socket.gethostname()}/repo-disi"
    bad: Dict[str, str] = {}
    for src, dest in files:
        try:
            with tempfile.TemporaryDirectory(prefix="cops-db-") as td:
                r = subprocess.run(["rclone", "copyto", _db_snapshot(src, os.path.join(td, "db")), f"{base}/{dest}"],
                                   capture_output=True, text=True, timeout=timeout)
            if r.returncode != 0:
                bad[src] = f"rc={r.returncode} {r.stderr[-150:]}"
        except sqlite3.Error as e:
            bad[src] = f"{type(e).__name__}: {e}"[:150]
        except (OSError, subprocess.TimeoutExpired) as e:
            bad[src] = type(e).__name__
    return bad


# ------------------------------------------------------------------ uzak host arşivleri (node_b, node_a)
def prune_remote_archives(mir: str, keep: int = 3, apply: bool = False) -> List[Tuple[str, int]]:
    """Eski uzak tgz'leri budar: host başına en yeni `keep` arşiv kalır. Silme YALNIZ en yeni arşiv doğrulanmışsa (başarıyla açıldı:
    extract/.done damgası onunla eşleşir) ve yalnız ondan eski arşivlere uygulanır. apply=False: kuru çalıştırma, yalnız listeler.
    Dönüş: [(yol, bayt)] silinecek/silinen. Çağıran, repo commit+push doğrulandıktan sonra çağırmalıdır."""
    import glob
    out: List[Tuple[str, int]] = []
    for hd in sorted(glob.glob(os.path.join(mir, "*"))):
        tgzs = sorted(glob.glob(os.path.join(hd, "*.tgz")), key=os.path.getmtime)
        if len(tgzs) <= max(1, keep):
            continue
        newest = tgzs[-1]
        try:
            if _read(os.path.join(hd, "extract", ".done")) != _arch_stamp(newest):
                continue                    # en yeni arşiv doğrulanmadı: hiçbir şey silinmez
        except OSError:
            continue
        for old in tgzs[:-max(1, keep)]:
            try:
                out.append((old, os.path.getsize(old)))
                if apply:
                    os.remove(old)
            except OSError:
                pass
    return out


def _arch_stamp(tgz: str) -> str:
    """`.done` damgası: ad + boyut + mtime_ns (aynı gün yeniden çekilen eşit boyutlu arşiv 'açıldı' sanılmasın)."""
    st = os.stat(tgz)
    return f"{os.path.basename(tgz)}:{st.st_size}:{st.st_mtime_ns}"


def ingest_remote_archives(mir: str) -> Dict[str, Any]:
    """mir/<host>/*.tgz (en yenisi) -> mir/<host>/extract/. Güvensiz veri: yalnız düz dosya/dizin, mutlak yol ve '..' reddedilir,
    mod 0600/0700. Aynı arşiv bir kez açılır (extract/.done). Dönüş: {host: açılan üye sayısı | 'atlandı'}."""
    import glob
    import shutil
    import tarfile
    out: Dict[str, Any] = {}
    for hd in sorted(glob.glob(os.path.join(mir, "*"))):
        tgzs = sorted(glob.glob(os.path.join(hd, "*.tgz")), key=os.path.getmtime)
        if not tgzs or not os.path.isdir(hd):
            continue
        tgz, host = tgzs[-1], os.path.basename(hd)
        ex = os.path.join(hd, "extract")
        stamp = _arch_stamp(tgz)
        done = os.path.join(ex, ".done")
        try:
            if os.path.exists(done) and _read(done) == stamp:
                out[host] = "atlandı"
                continue
            ex_final, ex = ex, ex + ".new"      # bozuk arşiv sağlam extract/'ı silmesin: önce yan dizine aç, başarılıysa değiştir
            shutil.rmtree(ex, ignore_errors=True)
            os.makedirs(ex, mode=0o700)
            n = 0
            with tarfile.open(tgz, "r:gz") as tf:
                for m in tf:
                    name = os.path.normpath(m.name)
                    if name.startswith(("/", "..")) or ".." in name.split(os.sep) or not (m.isreg() or m.isdir()):
                        continue
                    dest = os.path.join(ex, name)
                    if m.isdir():
                        os.makedirs(dest, mode=0o700, exist_ok=True)
                        continue
                    os.makedirs(os.path.dirname(dest), mode=0o700, exist_ok=True)
                    src = tf.extractfile(m)
                    if src is None:
                        continue
                    fd = os.open(dest, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
                    with os.fdopen(fd, "wb") as f:
                        shutil.copyfileobj(src, f)
                    os.utime(dest, (m.mtime, m.mtime))
                    n += 1
            with open(os.path.join(ex, ".done"), "w") as f:
                f.write(stamp)
            shutil.rmtree(ex_final, ignore_errors=True)
            os.replace(ex, ex_final)
            out[host] = n
        except (OSError, tarfile.TarError, EOFError) as e:
            shutil.rmtree(os.path.join(hd, "extract.new"), ignore_errors=True)
            out[host] = f"HATA {type(e).__name__}: {e}"[:160]
    return out
