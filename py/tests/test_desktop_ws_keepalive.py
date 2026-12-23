"""`/ws/desktop` vekili: yarı açık TCP'de iş parçacığı süresiz asılmasın (opus incelemesi, 22 Ara)."""
import socket
import unittest

from claudeops import remote_desktop


class Keepalive(unittest.TestCase):
    def test_options_set(self):
        a = socket.socket()
        try:
            remote_desktop.enable_keepalive(a, idle=20, interval=5, count=2)
            self.assertEqual(a.getsockopt(socket.SOL_SOCKET, socket.SO_KEEPALIVE), 1)
            if hasattr(socket, "TCP_KEEPIDLE"):
                self.assertEqual(a.getsockopt(socket.IPPROTO_TCP, socket.TCP_KEEPIDLE), 20)
                self.assertEqual(a.getsockopt(socket.IPPROTO_TCP, socket.TCP_KEEPINTVL), 5)
                self.assertEqual(a.getsockopt(socket.IPPROTO_TCP, socket.TCP_KEEPCNT), 2)
        finally:
            a.close()

    def test_unsupported_socket_is_silent(self):
        a, b = socket.socketpair()      # AF_UNIX: TCP seçenekleri yok; fırlatmamalı
        try:
            remote_desktop.enable_keepalive(a)
        finally:
            a.close(); b.close()

    def test_proxy_uses_it(self):
        import inspect
        from claudeops.commands import web
        src = inspect.getsource(web)
        self.assertGreaterEqual(src.count("remote_desktop.enable_keepalive("), 2)


if __name__ == "__main__":
    unittest.main()
