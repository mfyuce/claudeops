"""TBD#397 madde 6 (sahip, 4 Ara): SearXNG adresi yalnız kayıtlı portu KENDİ etiketli `claudeops-searxng-<kullanıcı>`
kapsayıcımız tutuyorsa verilir. Çok kullanıcılı makinede kayıtlı portta `/healthz` 200 veren başka bir süreç (başka
kullanıcının SearXNG'si ya da herhangi bir dinleyici) aramaların gideceği adres olmaz. Kullanıcının elle verdiği
`ucli_web.search_url` bu modülden geçmez (`test_ucli_web`). Docker'a, ağa dokunulmaz: `test_searxng` sahteleri.
Rust eşi: `tests/real_searxng.rs::a_healthy_port_counts_only_when_our_container_holds_it`, `parity_searxng` `arama-sahip-*`."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from claudeops import preview  # noqa: E402
from test_searxng import SxCase, sx  # noqa: E402


class AForeignListenerIsNeverUsed(SxCase):
    def setUp(self):
        super().setUp()
        self.save_state(port=8888)
        self.listening.add(8888)         # kayıtlı portta /healthz 200 veren, bizim olmayan süreç

    def test_no_container_at_all(self):
        self.assertIsNone(sx.ensure_search_url("vc"))
        self.assertEqual(self.verbs(), ["container inspect"])
        self.assertEqual(self.children, 1)            # kendi kapsayıcımız kurulmaya başlar (başka portta)

    def test_a_same_named_container_without_our_label(self):
        self.docker.add(self.name, ours=False, port=8888)
        self.assertIsNone(sx.ensure_search_url("vc"))
        self.assertIn("searxng_name_conflict", self.names())

    def test_our_container_publishes_another_port(self):
        self.docker.add(self.name, port=8890)
        self.assertEqual(sx.ensure_search_url("vc"), "http://127.0.0.1:8890/search")
        self.assertEqual(sx._read_state()["port"], 8890)

    def test_our_container_is_stopped_and_cannot_take_the_port_back(self):
        self.docker.add(self.name, running=False, port=8888)
        self.docker.start_ok = False                   # port başkasında: docker start "port is already allocated"
        self.assertIsNone(sx.ensure_search_url("vc"))
        self.assertIn("searxng_start_failed", self.names())

    def test_docker_recently_unavailable(self):
        sx._mark_down("daemon yok")
        self.assertIsNone(sx.ensure_search_url("vc"))
        self.assertEqual(self.docker.calls, [])

    def test_a_dry_run_does_not_trust_the_port_and_does_not_touch_docker(self):
        self.docker.add(self.name, port=8888)
        with preview.preview_only():
            self.assertIsNone(sx.ensure_search_url("vc"))
        self.assertEqual(self.docker.calls, [])


class OurRunningContainerIsUsed(SxCase):
    def test_the_published_port_of_our_running_container(self):
        self.docker.add(self.name, port=8888)
        self.assertEqual(sx.ensure_search_url("vc"), "http://127.0.0.1:8888/search")
        self.assertEqual(self.verbs(), ["container inspect"])


if __name__ == "__main__":
    unittest.main()
