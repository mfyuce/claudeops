"""Suite-geneli test hijyeni (GATE-TODO2 madde 4): TÜM paket koşarken gerçek ~/.claude/claudeops/settings.json ve
diag.log'a test yazmamış olmalı. Dosya adı `zzz`: `unittest discover` alfabetik sırayla en SON koşturur; anlık görüntü
modül İÇE AKTARILIRKEN alınır (discover tüm modülleri testlerden ÖNCE içe aktarır). Tek başına koşunca da geçer.

Not: canlı claudeops arka plan süreci diag.log'a meşru yazabilir; bu yüzden diag.log'da yalnız TEST İZİ taşıyan
yeni satırlar (sahte `name=cops` / `base_guard`) sızıntı sayılır, settings.json ise baytı baytına aynı kalmalı.
Çalıştırma: python3 -m unittest discover -s py/tests
"""
import hashlib
import os
import re
import unittest

_HOME = os.path.expanduser("~")
_REAL_DIR = os.path.join(_HOME, ".claude", "claudeops")
_SETTINGS = os.path.join(_REAL_DIR, "settings.json")
_DIAG = os.path.join(_REAL_DIR, "diag.log")
_LEAK = re.compile(rb'name["\']?\s*[=:]\s*["\']?cops(?![-\w])|base_guard')


def _sha(path):
    try:
        with open(path, "rb") as f:
            return hashlib.sha256(f.read()).hexdigest()
    except OSError:
        return None


def _size(path):
    try:
        return os.path.getsize(path)
    except OSError:
        return 0


_SETTINGS_BEFORE = _sha(_SETTINGS)
_DIAG_SIZE_BEFORE = _size(_DIAG)


def _leaked(added):
    """Eklenen diag.log baytlarında test izi var mı. Canlı süreç meşru bir `cops` durdurması yazabilir: gerçek durdurma aynı
    saniyede gerçek pid'li (>1) bir `kill_step` satırı bırakır; o saniyedeki `name=cops` satırları sızıntı sayılmaz.
    Test sahtesi (`guard`/`base_guard` işaretli ya da pid'siz kill_step) her durumda sızıntıdır."""
    import json
    live_secs = set()
    rows = []
    for line in added.splitlines():
        try:
            o = json.loads(line)
        except ValueError:
            rows.append((None, line, False))
            continue
        rows.append((o.get("ts"), line, True))
        if o.get("event") == "kill_step" and o.get("name") == "cops" and isinstance(o.get("pid"), int) and o["pid"] > 1:
            live_secs.add(o.get("ts"))
    for ts, line, ok in rows:
        if re.search(rb"base_guard|[\"']guard[\"']", line):
            return True
        if _LEAK.search(line) and not (ok and ts in live_secs):
            return True
    return False


class RealStateUntouched(unittest.TestCase):
    def test_leak_pattern_ignores_live_usage_sessions(self):
        self.assertIsNone(_LEAK.search(b'{"name": "cops-usage-copilot-1"}'))
        self.assertIsNotNone(_LEAK.search(b'{"event": "stop_end", "name": "cops"}'))

    def test_live_stop_sequence_is_not_a_leak(self):
        live = (b'{"ts": "2026-12-06T18:02:59", "event": "kill_step", "name": "cops", "pid": 3465887, "step": "done", "result": "clean"}\n'
                b'{"ts": "2026-12-06T18:02:59", "event": "stop_end", "name": "cops", "results": ["clean"]}\n')
        self.assertFalse(_leaked(live))
        self.assertTrue(_leaked(b'{"ts": "2026-12-06T18:02:59", "event": "stop_end", "name": "cops", "results": ["clean"]}\n'))
        self.assertTrue(_leaked(b'{"ts": "2026-12-06T18:02:59", "event": "stop_end", "name": "cops", "guard": true}\n'
                                b'{"ts": "2026-12-06T18:02:59", "event": "kill_step", "name": "cops", "pid": 0}\n'))

    def test_real_settings_json_unchanged(self):
        self.assertEqual(_SETTINGS_BEFORE, _sha(_SETTINGS), "test gerçek ~/.claude/claudeops/settings.json'u değiştirdi")

    def test_real_diag_log_has_no_test_traces(self):
        size = _size(_DIAG)
        if size <= _DIAG_SIZE_BEFORE:
            return
        with open(_DIAG, "rb") as f:
            f.seek(_DIAG_SIZE_BEFORE)
            added = f.read()
        self.assertFalse(_leaked(added), "test gerçek diag.log'a sahte olay yazdı")

    def test_diag_env_does_not_point_at_real_log(self):
        # İzolasyon bayrağı: conftest/steward_testlib diag yolunu geçici dizine alır (gerçek yola değil).
        diag = os.environ.get("CLAUDEOPS_DIAG_LOG")
        if diag:  # (kok neden duzeltmesi: test_000_diag_env.py discover'da env'i en basta kurar)
            self.assertNotEqual(os.path.realpath(diag), os.path.realpath(_DIAG))


if __name__ == "__main__":
    unittest.main()
