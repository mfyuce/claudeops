"""Ortak yalıtım (C7 kalanı: usage_poll, model_freshness, metrics_push altın üreticileri).

`claudeops` içe aktarılmadan ÖNCE durum dizini/HOME geçici dizine döner; ağ KAPALI (`socket.connect` istisna verir), saat/alt süreç
her üreticide taklit edilir. Çalıştırma: `PYTHONHASHSEED=0 python3 -B parity/<ad>_golden.py` (`-I` DEĞİL: kullanıcı site-packages gerekir).
"""
import atexit, json, math, os, shutil, socket, sys, tempfile, time

CRATE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PY = os.path.abspath(os.path.join(CRATE, "..", "..", "..", "py"))


def isolate():
    d = tempfile.mkdtemp(prefix="cops-periodic-parity-")
    atexit.register(shutil.rmtree, d, True)
    os.makedirs(os.path.join(d, "tmux"), mode=0o700)
    os.environ.update(CLAUDEOPS_DIR=os.path.join(d, "state"), HOME=os.path.join(d, "home"), CLAUDEOPS_EXTENSIONS="0",
                      CLAUDEOPS_DIAG_LOG=os.path.join(d, "diag.log"), TMUX_TMPDIR=os.path.join(d, "tmux"), TZ="UTC")
    for k in ("TMUX", "CLAUDEOPS_FRONT_SECRET", "COPSD_METRICS_ADDR", "CLAUDEOPS_STORE_BACKEND", "CLAUDEOPS_DB_URL"):
        os.environ.pop(k, None)
    os.makedirs(os.environ["HOME"])
    os.makedirs(os.environ["CLAUDEOPS_DIR"])
    time.tzset()
    sys.dont_write_bytecode = True
    sys.path.insert(0, PY)

    def no_net(*a, **k):
        raise OSError("ağ kapalı (parite)")
    socket.socket.connect = no_net
    socket.create_connection = no_net
    return d


def enc(x):
    """JSON'a etiketli kodlama: NaN/Inf/-0.0 -> {"$f": ..}, i64 dışı tam sayı -> {"$i": ".."} (serde_json bunları taşıyamaz)."""
    if isinstance(x, bool) or x is None or isinstance(x, str):
        return x
    if isinstance(x, int):
        return x if -(2 ** 63) <= x < 2 ** 63 else {"$i": str(x)}
    if isinstance(x, float):
        if math.isnan(x):
            return {"$f": "nan"}
        if math.isinf(x):
            return {"$f": "inf" if x > 0 else "-inf"}
        if x == 0.0 and math.copysign(1.0, x) < 0:
            return {"$f": "-0"}
        return x
    if isinstance(x, (list, tuple)):
        return [enc(v) for v in x]
    if isinstance(x, dict):
        return {k: enc(v) for k, v in x.items()}
    if isinstance(x, (set, frozenset)):
        return [enc(v) for v in sorted(x)]
    raise TypeError(type(x))


def dec(x):
    """`enc`in tersi (girdi vektörlerini yazarken elle etiket kullanmak için)."""
    if isinstance(x, dict):
        if set(x) == {"$f"}:
            return {"nan": float("nan"), "inf": float("inf"), "-inf": float("-inf"), "-0": -0.0}[x["$f"]]
        if set(x) == {"$i"}:
            return int(x["$i"])
        return {k: dec(v) for k, v in x.items()}
    if isinstance(x, list):
        return [dec(v) for v in x]
    return x


def dump(path, obj):
    with open(path, "w", encoding="utf-8") as f:
        json.dump(enc(obj), f, ensure_ascii=False, indent=1)
        f.write("\n")
