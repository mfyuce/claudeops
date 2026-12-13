"""`web.token.prev` geçiş süresi: cops-auth `previous_token_stays_valid_in_grace_file_until_it_expires` Python eşdeğeri."""
import os
import shutil
import tempfile
import time
import unittest

from claudeops import extensions, token_prev
from claudeops.commands import web


class _H:
    """`_Handler._authorized` gövdesini ağsız çalıştırmak için asgari örnek."""
    token = ""
    _authorized = web._Handler._authorized

    def __init__(self, path, headers=None):
        self.path = path
        self.headers = headers or {}


class TestTokenPrev(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="cops-tokprev-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.tf = os.path.join(self.d, "web.token")

    def w(self, name, body, mode=0o600):
        p = os.path.join(self.d, name)
        with open(p, "w") as f:
            f.write(body)
        os.chmod(p, mode)

    def auth(self, query="", bearer=None, token="yeniyeniyeni"):
        h = _H("/api/x" + (("?" + query) if query else ""), {"Authorization": bearer} if bearer else {})
        h.token = token
        old = web.TOKEN_FILE
        web.TOKEN_FILE = self.tf
        try:
            return h._authorized()
        finally:
            web.TOKEN_FILE = old

    def test_grace_file_until_it_expires(self):
        self.w("web.token", "yeniyeniyeni\n")
        self.assertFalse(self.auth("token=eskieski"), "prev dosyası yok")
        self.w("web.token.prev", "eskieski\npending\n")
        self.assertTrue(self.auth("token=eskieski"), "pending = süresiz")
        self.assertTrue(self.auth(bearer="Bearer eskieski"))
        self.assertTrue(self.auth("token=yeniyeniyeni"))
        self.assertFalse(self.auth("token=baskasi"))
        old_cookie = extensions.cookie_value("eskieski")
        hdr = f"cops_ext={old_cookie}"
        self.assertTrue(token_prev.cookie_matches(hdr, self.tf, "yeniyeniyeni", extensions.COOKIE_NAME), "eski çerez de geçerli")
        self.w("web.token.prev", f"eskieski\n{int(time.time()) + 3600}\n")
        self.assertTrue(self.auth("token=eskieski"), "süre dolmadı")
        self.w("web.token.prev", f"eskieski\n{int(time.time()) - 1}\n")
        self.assertFalse(self.auth("token=eskieski"), "süre doldu")
        self.assertFalse(token_prev.cookie_matches(hdr, self.tf, "yeniyeniyeni", extensions.COOKIE_NAME))
        self.w("web.token.prev", "eskieski\npending\n", 0o644)
        self.assertFalse(self.auth("token=eskieski"), "izinli prev dosyası yok sayılır")
        self.w("web.token.prev", "eskieski\nbozuk\n")
        self.assertFalse(self.auth("token=eskieski"), "bozuk satır = yok")
        self.w("web.token.prev", "eskieski\n")
        self.assertFalse(self.auth("token=eskieski"), "ikinci satır yok = bozuk")
        self.w("web.token.prev", "\npending\n")
        self.assertFalse(self.auth("token="), "boş eski token kapıyı açmaz")

    def test_prev_alone_does_not_open_gate_when_new_token_empty(self):
        self.w("web.token.prev", "eskieski\npending\n")
        self.assertFalse(self.auth("token=eskieski", token=""))
        self.assertFalse(token_prev.cookie_matches(f"cops_ext={extensions.cookie_value('eskieski')}", self.tf, "", extensions.COOKIE_NAME))

    def test_non_ascii_candidate_is_rejected_not_500(self):
        self.w("web.token", "yeniyeniyeni\n")
        self.w("web.token.prev", "eskieski\npending\n")
        self.assertFalse(self.auth("token=%C3%A7%C4%B1k"))


if __name__ == "__main__":
    unittest.main()
