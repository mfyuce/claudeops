"""`front` Python hataları (docs/rs-cli.md "Python hatası?" 1-8): Rust `cops-cli` ile aynı davranış (sahip: kapalı yön).

Gerçek systemctl, gerçek birim dizini ve gerçek durum dizini HİÇ kullanılmaz: yollar geçici dizinde, `_sc`, `port_busy`,
`_port_owner` sahte (Rust `src/front/tests.rs` `World` karşılığı)."""
import contextlib, io, os, sys, tempfile, time, unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from claudeops.commands import front_cmd as f  # noqa: E402

LIVE = "[Service]\nExecStart=/bin/bash -ic '/usr/bin/python3 -m claudeops web'\n"
L, I = "127.0.0.1:8765", "127.0.0.1:28765"
REAL_OWNER = f._port_owner      # Env sahtesiyle değiştirir; gerçek /proc taraması testleri bunu çağırır
REAL_UNIT_PATHS = getattr(f, "_unit_paths", None)


class World:
    """Sahte dünya: port sahipleri (kanonik `ip:port` -> sahip), systemctl çağrıları, başarısız komutlar, etkiler."""

    def __init__(self):
        self.owners = {}
        self.calls = []
        self.fail = {}
        self.fail_always = {}
        self.effects = []
        self.front_active = False
        self.front_enabled = False
        self.query_err = False
        self.units = ("", [])          # `systemctl --user show` (FragmentPath, DropInPaths); str = hata

    def unit_paths(self):
        if isinstance(self.units, str):
            raise f._ScError(self.units)
        return self.units

    def busy(self, hp):
        return self.owners.get(hp, ("none",)) != ("none",)

    def owner(self, hp):
        return self.owners.get(hp, ("none",))

    def sc(self, *a):
        cmd = " ".join(a)
        if a[:2] in (("is-active", "--quiet"), ("is-enabled", "--quiet")):
            if self.query_err:
                raise f._ScError("systemctl başlatılamadı")
            return 0 if (self.front_active if a[0] == "is-active" else self.front_enabled) else 3
        self.calls.append(cmd)
        if cmd in self.fail:
            return self.fail.pop(cmd)
        if cmd in self.fail_always:
            return self.fail_always[cmd]
        for c, hp, o in list(self.effects):
            if c == cmd:
                self.owners[hp] = o
        return 0


def unit(name):
    return ("holders", [(10, name)])


class Env(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(); self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.state = self.root / "durum dizini %h $X"
        ud = self.root / "home" / ".config" / "systemd" / "user"
        ud.mkdir(parents=True)
        self.web, self.front, self.dropin = ud / "claudeops-web.service", ud / "claudeops-front.service", \
            ud / "claudeops-web.service.d" / "front.conf"
        self.web.write_text(LIVE)
        self.bin = self.root / "copsd"
        self.bin.write_text("#!/bin/sh\n"); self.bin.chmod(0o755)
        self.w = World()
        for p in (mock.patch.object(f.front_mod.paths, "CLAUDEOPS_DIR", str(self.state)),
                  mock.patch.object(f, "WEB_UNIT", self.web), mock.patch.object(f, "FRONT_UNIT", self.front),
                  mock.patch.object(f, "DROPIN", self.dropin), mock.patch.object(f, "DIST_DIR", "/repo/py/webui/dist"),
                  mock.patch.object(f, "port_busy", self.w.busy), mock.patch.object(f, "_port_owner", self.w.owner),
                  mock.patch.object(f, "_sc", self.w.sc), mock.patch.object(f, "_unit_paths", self.w.unit_paths, create=True),
                  mock.patch.dict(f._TIMING, {"front_up": 0.05, "port_free": 0.05, "web_up": 0.05, "poll": 0.005}),
                  mock.patch.dict(os.environ, {"CLAUDEOPS_FRONT_SECRET": ""})):
            p.start(); self.addCleanup(p.stop)

    def run_front(self, action, apply=False, listen=L, internal=I, binp=None):
        out = io.StringIO()
        args = SimpleNamespace(action=action, apply=apply, listen=listen, internal=internal, bin=binp or str(self.bin))
        with contextlib.redirect_stdout(out):
            rc = f.run(args)
        return rc, out.getvalue()


    def web_outside(self):
        """Canlıdaki "kapalı" durum: web dış portta, ön kapı yok (Rust `Env::web_outside`)."""
        self.w.owners[L] = unit(f.WEB_UNIT_NAME)
        self.w.effects = [("restart claudeops-web.service", L, ("none",)),
                          ("restart claudeops-web.service", I, unit(f.WEB_UNIT_NAME)),
                          ("enable --now claudeops-front.service", L, unit(f.FRONT_UNIT_NAME))]

    def front_on(self):
        """"Açık" durum: ön kapı dışta, web içte, drop-in yazılı (Rust `Env::front_on`)."""
        self.dropin.parent.mkdir(parents=True, exist_ok=True)
        self.dropin.write_text("eski drop-in\n")
        self.front.write_text("eski birim\nExecStart=/x/copsd --listen 127.0.0.1:8765 --upstream y\n")
        w = self.w
        w.front_active = w.front_enabled = True
        w.owners[L], w.owners[I] = unit(f.FRONT_UNIT_NAME), unit(f.WEB_UNIT_NAME)
        w.effects = [("disable --now claudeops-front.service", L, ("none",)),
                     ("restart claudeops-web.service", I, ("none",)),
                     ("restart claudeops-web.service", L, unit(f.WEB_UNIT_NAME)),
                     ("enable --now claudeops-front.service", L, unit(f.FRONT_UNIT_NAME))]


class P1Addresses(Env):
    """1: `--internal 28765` bozuk birim, sayı olmayan port döküm, `[::1]` hata -> geçersiz adres ENGEL / `status` rc 1."""

    def test_bad_internal_addresses_are_blockers_not_crashes(self):
        for bad in ("28765", "127.0.0.1:abc", "127.0.0.1:0", "127.0.0.1:70000", "[::1]:28765", "localhost:28765", ""):
            rc, out = self.run_front("on", True, L, bad)
            self.assertEqual(rc, 1, f"{bad}: {out}")
            self.assertIn("geçersiz --internal", out, bad)
            self.assertEqual(self.w.calls, [], bad)
            self.assertFalse(self.front.exists(), bad)
            self.assertFalse((self.state / "front.secret").exists(), bad)

    def test_bad_listen_is_a_blocker_and_ipv6_listen_is_fine(self):
        rc, out = self.run_front("on", False, "8765", I)
        self.assertEqual(rc, 1)
        self.assertIn('geçersiz --listen: "8765": IP:port biçiminde değil (iki nokta yok)', out)
        rc, out = self.run_front("on", False, "[::1]:8765", I)
        self.assertEqual(rc, 0, out)
        rc, out = self.run_front("on", False, I, I)
        self.assertEqual(rc, 1)
        self.assertIn("dış ve iç adres çakışıyor: 127.0.0.1:28765 / 127.0.0.1:28765", out)

    def test_status_reports_bad_address_without_crashing(self):
        rc, out = self.run_front("status", False, "[::1]:8765", "28765")
        self.assertEqual(rc, 1)
        self.assertIn("port [::1]:8765: boş\n", out)
        self.assertIn('port 28765: geçersiz adres ("28765": IP:port biçiminde değil (iki nokta yok))\n', out)

    def test_parse_rules_match_rust(self):
        self.assertEqual(f._fmt(f._parse_listen("127.0.0.1:08765")), "127.0.0.1:8765")
        self.assertEqual(f._fmt(f._parse_listen("[::1]:8765")), "[::1]:8765")
        for bad in ("28765", "127.0.0.1:", "127.0.0.1:abc", "127.0.0.1:+80", "127.0.0.1:0", "127.0.0.1:65536",
                    "127.0.0.1:999999", "localhost:8765", ":8765", "[::1:8765", "::1:8765", "127.0.0.1:８７",
                    "[::1%lo]:8765", "01.2.3.4:80"):
            with self.assertRaises(ValueError, msg=bad):
                f._parse_listen(bad)
        with self.assertRaises(ValueError) as c:
            f._parse_internal("[::1]:28765")
        self.assertIn("IPv6", str(c.exception))
        self.assertEqual(str(c.exception),
                         '"[::1]:28765": iç adres IPv6 olamaz (Python web yalnız IPv4 dinler: ThreadingHTTPServer AF_INET)')
        self.assertEqual(f._rdbg('a"b\\c\n\x1b'), '"a\\"b\\\\c\\n\\u{1b}"')


class P2ForeignInternalPort(Env):
    """2: drop-in varken iç portu yabancı süreç tutuyorsa ön kapı ona vekil olmasın (ENGEL)."""

    def test_foreign_process_on_internal_port_blocks_even_with_dropin(self):
        self.front_on()
        self.w.owners["127.0.0.1:29999"] = ("holders", [(99, None)])
        rc, out = self.run_front("on", True, L, "127.0.0.1:29999")
        self.assertEqual(rc, 1, out)
        self.assertIn("iç port başka bir süreçte: 127.0.0.1:29999 (pid 99 (birimsiz)); drop-in var ama dinleyen "
                      "claudeops-web.service değil", out)
        self.assertEqual(self.w.calls, [])
        self.assertEqual(self.dropin.read_text(), "eski drop-in\n")
        for o in (("other_user", 5), ("unknown",), unit("other.service"), ("holders", [(1, f.WEB_UNIT_NAME), (2, None)])):
            self.w.owners[I] = o
            rc, out = self.run_front("on", True, L, I)
            self.assertEqual(rc, 1, o)
            self.assertIn("başka bir süreçte", out)
        self.assertEqual(self.w.calls, [])

    def test_our_web_on_internal_port_is_a_reapply(self):
        self.front_on()
        self.w.effects = []
        rc, out = self.run_front("on", True, L, I)
        self.assertEqual(self.w.calls[:3], ["daemon-reload", "enable --now claudeops-front.service",
                                            "restart claudeops-front.service"], out)

    def test_real_listener_is_found_with_our_pid(self):
        import socket
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0)); s.listen()
            hp = "127.0.0.1:%d" % s.getsockname()[1]
            o = REAL_OWNER(hp)
            self.assertEqual(o[0], "holders", o)
            self.assertIn(os.getpid(), [p for p, _ in o[1]])
            self.assertFalse(f._is_unit(o, f.WEB_UNIT_NAME))
        self.assertEqual(REAL_OWNER(hp), ("none",))

    def test_fake_proc_tree_unit_detection(self):
        p = self.root / "proc"
        (p / "net").mkdir(parents=True)
        head = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n"
        uid = os.getuid()
        addr = "0100007F" if sys.byteorder == "little" else "7F000001"
        (p / "net" / "tcp").write_text(f"{head}   0: {addr}:6FDD 00000000:0000 0A 00000000:00000000 00:00000000 "
                                       f"00000000  {uid}        0 4242 1 0 100 0 0 10 0\n")
        (p / "77" / "fd").mkdir(parents=True)
        os.symlink("socket:[4242]", p / "77" / "fd" / "3")
        (p / "77" / "cgroup").write_text("0::/user.slice/user-1000.slice/user@1000.service/app.slice/claudeops-web.service\n")
        with mock.patch.object(f, "_PROC", str(p)):
            self.assertTrue(f._is_unit(REAL_OWNER("127.0.0.1:28637"), f.WEB_UNIT_NAME))
            (p / "78" / "fd").mkdir(parents=True)
            os.symlink("socket:[4242]", p / "78" / "fd" / "9")
            (p / "78" / "cgroup").write_text("0::/user.slice/x.scope/\n")
            self.assertFalse(f._is_unit(REAL_OWNER("127.0.0.1:28637"), f.WEB_UNIT_NAME))
            hybrid = ("12:pids:/user.slice/user-1000.slice/user@1000.service\n"
                      "1:name=systemd:/user.slice/user-1000.slice/user@1000.service/app.slice/claudeops-web.service\n"
                      "0::/user.slice/user-1000.slice/user@1000.service/app.slice/claudeops-web.service\n")
            (p / "78" / "cgroup").write_text(hybrid)
            self.assertEqual(f._unit_of(str(p), 78), f.WEB_UNIT_NAME)
            self.assertTrue(f._is_unit(REAL_OWNER("127.0.0.1:28637"), f.WEB_UNIT_NAME))
            (p / "78" / "cgroup").write_text("12:pids:/user.slice/user-1000.slice/user@1000.service\n"
                                             "1:name=systemd:/u/app.slice/claudeops-front.service\n")
            self.assertEqual(f._unit_of(str(p), 78), f.FRONT_UNIT_NAME)
            (p / "78" / "cgroup").write_text("12:pids:/user.slice/u@1.service\n")
            self.assertIsNone(f._unit_of(str(p), 78))
            with mock.patch.object(f.os, "getuid", lambda: uid + 1):
                self.assertEqual(REAL_OWNER("127.0.0.1:28637"), ("other_user", uid))
            self.assertEqual(f._describe(("holders", [(1, None), (2, "a.service")])), "pid 1 (birimsiz), pid 2 (a.service)")


class P5RelativeBin(Env):
    """5: göreli `--bin` birime göreli yazılıyordu (systemd reddeder); çalıştırılamaz ikili de engel."""

    def test_relative_bin_is_a_blocker(self):
        rel = self.root / "rel-copsd"
        rel.write_text("#!/bin/sh\n"); rel.chmod(0o755)
        cwd = os.getcwd()
        os.chdir(self.root); self.addCleanup(os.chdir, cwd)
        rc, out = self.run_front("on", True, L, I, binp="rel-copsd")
        self.assertEqual(rc, 1, out)
        self.assertIn("ENGEL:\n  ikili yolu mutlak değil: rel-copsd (systemd ExecStart mutlak yol ister)\n", out)
        self.assertEqual(self.w.calls, [])
        self.assertFalse(self.front.exists())

    def test_non_executable_bin_is_a_blocker(self):
        self.bin.chmod(0o644)
        rc, out = self.run_front("on", False)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"ikili çalıştırılabilir dosya değil: {self.bin}\n", out)
        rc, out = self.run_front("on", False, binp=str(self.root))
        self.assertIn(f"ikili çalıştırılabilir dosya değil: {self.root}\n", out)


class P6Quoting(Env):
    """6: `bin`/`dist` tırnaksızdı, boşluklu yol ExecStart'ı bölüyordu; denetim karakterli yol birimi bozuyordu."""

    def test_bin_and_dist_with_spaces_are_quoted(self):
        with mock.patch.object(f, "DIST_DIR", Path("/a b/dist")):
            u = f._unit_text("/x y/copsd", "a:1", "b:2")
        self.assertIn('ExecStart="/x y/copsd" --listen a:1 --upstream b:2 --dist "/a b/dist" --state-dir', u)
        u = f._unit_text("/b/copsd", "a:1", "b:2")
        self.assertIn("ExecStart=/b/copsd --listen a:1 --upstream b:2 --dist /repo/py/webui/dist --state-dir", u)
        with mock.patch.object(f, "DIST_DIR", "/d%i$X"):
            self.assertIn('ExecStart="/b\\"q" --listen a:1 --upstream b:2 --dist "/d%%i$$X"', f._unit_text('/b"q', "a:1", "b:2"))

    def test_applied_unit_with_spaced_bin_has_one_execstart_word(self):
        b = self.root / "ikili dizini" / "copsd"
        b.parent.mkdir(); b.write_text("#!/bin/sh\n"); b.chmod(0o755)
        self.web_outside()
        rc, out = self.run_front("on", True, binp=str(b))
        self.assertEqual(rc, 0, out)
        line = [x for x in self.front.read_text().splitlines() if x.startswith("ExecStart=")][0]
        self.assertTrue(line.startswith(f'ExecStart="{b}" --listen '), line)

    def test_control_characters_in_paths_block(self):
        b = self.root / "a\nExecStartPre=evil"
        b.write_text(""); b.chmod(0o755)
        rc, out = self.run_front("on", True, binp=str(b))
        self.assertEqual(rc, 1, out)
        self.assertIn('ikili yolu denetim karakteri içeriyor (birim dosyasını bozar): "%s/a\\nExecStartPre=evil"' % self.root, out)
        self.assertEqual(self.w.calls, [])
        self.assertFalse(self.front.exists())
        with mock.patch.object(f.front_mod.paths, "CLAUDEOPS_DIR", str(self.root / "s\tx")):
            rc, out = self.run_front("on", False)
        self.assertIn("durum dizini yolu denetim karakteri içeriyor", out)


class P7SecretEnv(Env):
    """7: `CLAUDEOPS_FRONT_SECRET` doluyken `ensure_secret` dosya üretmiyordu; ortam yalnız CLI kabuğunda olduğundan copsd ve
    web birimleri gizlisiz kalıyordu. Dosya ortamdan bağımsız üretilir; okumada ortam yine önce gelir."""

    def test_env_does_not_prevent_the_file(self):
        with mock.patch.dict(os.environ, {"CLAUDEOPS_FRONT_SECRET": "ortam"}):
            v = f.front_mod.ensure_secret()
            self.assertEqual(len(v), 64)
            p = self.state / "front.secret"
            self.assertEqual(p.read_text(), v + "\n")
            self.assertEqual(f.front_mod.ensure_secret(), v)
            self.assertEqual(f.front_mod.read_secret(), "ortam")
        self.assertEqual(f.front_mod.read_secret(), v)

    def test_front_on_writes_the_file_even_with_env(self):
        self.w.owners[L] = unit(f.WEB_UNIT_NAME)
        with mock.patch.dict(os.environ, {"CLAUDEOPS_FRONT_SECRET": "ortam"}):
            self.run_front("on", True)
        self.assertTrue((self.state / "front.secret").is_file())


class P8RelativeStateDir(unittest.TestCase):
    """8: göreli `CLAUDEOPS_DIR` `py/cops`un `cd py/` adımı yüzünden `py/` altına çözülüyordu (gizli, birim `--state-dir`
    oraya gidiyordu). Artık açık hata, hiçbir şey yazılmaz (Rust `Roots::check_absolute` ile aynı)."""

    PY = Path(__file__).resolve().parents[1]

    def _env(self, d):
        env = {k: v for k, v in os.environ.items() if k != "CLAUDEOPS_DIR"}
        env.update(CLAUDEOPS_DIR=d, CLAUDEOPS_EXTENSIONS="off")
        return env

    def test_relative_state_dir_is_refused_before_anything_is_written(self):
        import subprocess
        rel = "cops-goreli-durum-testi"
        self.assertFalse((self.PY / rel).exists())
        with tempfile.TemporaryDirectory() as cwd:
            for argv in (["python3", "-c", "import claudeops.paths"], [str(self.PY / "cops"), "front", "status"]):
                r = subprocess.run(argv, cwd=self.PY if argv[0] == "python3" else cwd, env=self._env(rel),
                                   capture_output=True, text=True, timeout=120)
                self.assertEqual(r.returncode, 1, (argv, r.stdout, r.stderr))
                self.assertEqual(r.stderr, f"CLAUDEOPS_DIR göreli ({rel}): mutlak yol verin\n", argv)
                self.assertEqual(r.stdout, "")
                self.assertFalse((self.PY / rel).exists())
                self.assertEqual(os.listdir(cwd), [])

    def test_absolute_state_dir_still_works(self):
        import subprocess
        with tempfile.TemporaryDirectory() as d:
            r = subprocess.run(["python3", "-c", "from claudeops import paths; print(paths.CLAUDEOPS_DIR)"], cwd=self.PY,
                               env=self._env(d), capture_output=True, text=True, timeout=120)
            self.assertEqual((r.returncode, r.stdout), (0, d + "\n"), r.stderr)


class P3Rollback(Env):
    """3: `on`/`off` yarıda kalınca geri alma yoktu, `off` `disable --now` sonucunu yok sayıyordu, birim dosyaları yerinde
    kesilip yazılıyordu, ön kapının dinlediği / web'in döndüğü doğrulanmıyordu. Rust `front::on/off` ile aynı."""

    def test_applied_on_succeeds_and_verifies(self):
        self.web_outside()
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 0, out)
        self.assertTrue(out.endswith("açıldı: dış 127.0.0.1:8765 -> iç 127.0.0.1:28765\n"), out)
        self.assertEqual(self.dropin.read_text(), "[Service]\nExecStart=\nExecStart=/bin/bash -ic '/usr/bin/python3 -m "
                                                  "claudeops web --host 127.0.0.1 --port 28765'\n")
        self.assertEqual(self.w.calls, ["daemon-reload", "restart claudeops-web.service",
                                        "enable --now claudeops-front.service"])
        self.assertEqual([x for x in os.listdir(self.front.parent) if x.startswith(".")], [])

    def test_on_rolls_back_at_every_systemctl_step(self):
        steps = ["daemon-reload", "restart claudeops-web.service", "enable --now claudeops-front.service"]
        undo = [["daemon-reload"], ["daemon-reload", "restart claudeops-web.service"],
                ["disable --now claudeops-front.service", "daemon-reload", "restart claudeops-web.service"]]
        for i, step in enumerate(steps):
            with self.subTest(step=step):
                self.setUp()
                self.web_outside()
                self.w.fail[step] = 5
                rc, out = self.run_front("on", True)
                self.assertEqual(rc, 1, out)
                self.assertIn(f"HATA: systemctl --user {step}\n  neden: çıkış 5\nGERİ ALMA:\n", out)
                self.assertIn("geri alındı: birim dosyaları ve servisler önceki durumda\n", out)
                self.assertFalse(self.front.exists())
                self.assertFalse(self.dropin.exists())
                self.assertEqual(self.w.calls[i + 1:], undo[i])

    def test_front_not_listening_is_rolled_back(self):
        self.web_outside()
        self.w.effects = [e for e in self.w.effects if e[0] != "enable --now claudeops-front.service"
                          and not (e[0] == "restart claudeops-web.service" and e[1] == L)]
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 1)
        self.assertIn("HATA: ön kapı 127.0.0.1:8765 üzerinde dinlemiyor (0 sn içinde claudeops-front.service görülmedi: "
                      "pid 10 (claudeops-web.service))", out)
        self.assertIn("geri alındı", out)
        self.assertEqual(self.w.calls[3:], ["disable --now claudeops-front.service", "daemon-reload",
                                            "restart claudeops-web.service"])

    def test_on_web_not_on_internal_is_rolled_back(self):
        self.web_outside()
        self.w.effects = [e for e in self.w.effects if not (e[0] == "restart claudeops-web.service" and e[1] == I)]
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 1, out)
        self.assertIn("HATA: web iç adreste 127.0.0.1:28765 doğrulanamadı", out)
        self.assertIn("geri alındı", out)
        self.assertFalse(self.dropin.exists())

    def test_reapply_failure_restores_previous_unit_and_restarts_old_front(self):
        self.front_on()
        self.w.fail_always["restart claudeops-front.service"] = 1
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 1, out)
        self.assertTrue(self.front.read_text().startswith("eski birim"))
        self.assertEqual(self.dropin.read_text(), "eski drop-in\n")
        self.assertIn("  systemctl --user restart claudeops-front.service: HATA (çıkış 1)\n", out)
        self.assertIn("GERİ ALMA BAŞARISIZ: yukarıda HATA yazan adımları elle tamamlayın", out)

    def test_write_failure_restores_files_without_systemctl(self):
        self.dropin.parent.mkdir(parents=True)
        self.dropin.parent.chmod(0o500)
        self.addCleanup(self.dropin.parent.chmod, 0o700)
        self.front.write_text("onceki")
        self.front.chmod(0o640)
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 1)
        self.assertIn(f"HATA: yazılamadı: {self.dropin}: ", out)
        self.assertEqual(self.front.read_text(), "onceki")
        self.assertEqual(self.front.stat().st_mode & 0o777, 0o640)
        self.assertIn(f"  geri yaz: {self.front} (önceki içerik): tamam\n  sil: {self.dropin} (önceden yoktu): tamam\n", out)
        self.assertIn("geri alındı", out)
        self.assertEqual(self.w.calls, [])

    def test_on_listen_change_failure_restarts_old_front_instead_of_stopping_it(self):
        self.front_on()
        self.w.effects = []
        rc, out = self.run_front("on", True, "127.0.0.1:9000", I)
        self.assertEqual(rc, 1, out)
        self.assertIn("ön kapı 127.0.0.1:9000 üzerinde dinlemiyor", out)
        self.assertIn("geri alındı", out)
        self.assertEqual(self.w.calls, ["daemon-reload", "enable --now claudeops-front.service",
                                        "restart claudeops-front.service", "daemon-reload",
                                        "restart claudeops-front.service"])
        self.assertTrue(self.front.read_text().startswith("eski birim"))

    def test_on_rollback_keeps_previous_enablement(self):
        self.front_on()
        self.w.front_enabled = False
        self.w.fail["restart claudeops-front.service"] = 1
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 1, out)
        self.assertEqual(self.w.calls[3:], ["daemon-reload", "restart claudeops-front.service",
                                            "disable claudeops-front.service"])
        self.setUp()
        self.web_outside()
        self.w.front_enabled = True
        self.w.fail["enable --now claudeops-front.service"] = 1
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 1, out)
        self.assertEqual(self.w.calls[3:], ["stop claudeops-front.service", "daemon-reload", "restart claudeops-web.service"])

    def test_unknown_front_state_changes_nothing(self):
        for action in ("on", "off"):
            with self.subTest(action=action):
                self.setUp()
                self.front_on()
                self.w.query_err = True
                rc, out = self.run_front(action, True)
                self.assertEqual(rc, 1, out)
                self.assertIn("HATA: claudeops-front.service durumu okunamadı: systemctl başlatılamadı (hiçbir şey değişmedi)", out)
                self.assertEqual(self.w.calls, [])
                self.assertEqual(self.dropin.read_text(), "eski drop-in\n")
                self.assertFalse((self.state / "front.secret").exists())

    def test_unreadable_web_unit_is_a_blocker(self):
        self.web.write_bytes(b"[Service]\nExecStart=\xff web\n")
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"ENGEL:\n  claudeops-web.service okunamadı: {self.web}: UTF-8 değil\n", out)
        self.assertEqual(self.w.calls, [])

    def test_off_success_sequence_and_verifies_web(self):
        self.front_on()
        rc, out = self.run_front("off", True, "9.9.9.9:1", I)
        self.assertEqual(rc, 0, out)
        self.assertTrue(out.endswith("kapandı\n"))
        self.assertFalse(self.dropin.exists())
        self.assertEqual(self.w.calls, ["disable --now claudeops-front.service", "daemon-reload",
                                        "restart claudeops-web.service"])

    def test_off_disable_failure_changes_nothing(self):
        self.front_on()
        self.w.fail["disable --now claudeops-front.service"] = 1
        rc, out = self.run_front("off", True)
        self.assertEqual(rc, 1)
        self.assertIn("HATA: systemctl --user disable --now claudeops-front.service\n  neden: çıkış 1\n", out)
        self.assertEqual(self.dropin.read_text(), "eski drop-in\n")
        self.assertEqual(self.w.calls, ["disable --now claudeops-front.service", "enable --now claudeops-front.service"])

    def test_off_disable_failure_keeps_stopped_front_stopped(self):
        self.front_on()
        self.w.front_active = self.w.front_enabled = False
        self.w.fail["disable --now claudeops-front.service"] = 1
        rc, out = self.run_front("off", True)
        self.assertEqual(rc, 1, out)
        self.assertEqual(self.w.calls, ["disable --now claudeops-front.service"])
        self.assertIn("geri alındı", out)

    def test_off_web_restart_failure_returns_to_front(self):
        self.front_on()
        self.w.fail_always["restart claudeops-web.service"] = 3
        rc, out = self.run_front("off", True)
        self.assertEqual(rc, 3, "Python'un eski davranışı gibi restart'ın kodu")
        self.assertIn("HATA: web restart\n", out)
        self.assertEqual(self.dropin.read_text(), "eski drop-in\n")
        self.assertEqual(self.w.calls[3:], ["daemon-reload", "restart claudeops-web.service",
                                            "enable --now claudeops-front.service"])
        self.assertIn("GERİ ALMA BAŞARISIZ", out)

    def test_off_web_not_back_outside_is_rolled_back(self):
        self.front_on()
        self.w.effects = [e for e in self.w.effects if not (e[0] == "restart claudeops-web.service" and e[1] == L)]
        rc, out = self.run_front("off", True)
        self.assertEqual(rc, 1)
        self.assertIn("HATA: web 127.0.0.1:8765 üzerinde doğrulanamadı (0 sn: dinleyen soket bulunamadı)", out)
        self.assertIn("geri alındı", out)
        self.assertEqual(self.dropin.read_text(), "eski drop-in\n")

    def test_off_port_not_released_stops_before_touching_web(self):
        self.front_on()
        self.w.effects = []
        rc, out = self.run_front("off", True)
        self.assertEqual(rc, 1)
        self.assertIn("HATA: dış port 127.0.0.1:8765 boşalmadı (pid 10 (claudeops-front.service)); web oraya dönemez", out)
        self.assertTrue(self.dropin.exists())
        self.assertEqual(self.w.calls, ["disable --now claudeops-front.service", "enable --now claudeops-front.service"])

    def test_off_without_front_unit_ignores_disable_error(self):
        self.w.owners[L] = unit(f.WEB_UNIT_NAME)
        self.w.fail["disable --now claudeops-front.service"] = 5
        rc, out = self.run_front("off", True)
        self.assertEqual(rc, 0, out)
        self.assertIn("(not: claudeops-front.service birimi yok; durdurma hatası yok sayıldı)\n", out)

    def test_off_verifies_web_on_its_own_port_when_front_listen_differs(self):
        self.front_on()
        alt = "127.0.0.1:9000"
        self.front.write_text("ExecStart=/x/copsd --listen 127.0.0.1:9000 --upstream y\n")
        del self.w.owners[L]
        self.w.owners[alt] = unit(f.FRONT_UNIT_NAME)
        self.w.effects = [("disable --now claudeops-front.service", alt, ("none",)),
                          ("restart claudeops-web.service", L, unit(f.WEB_UNIT_NAME))]
        rc, out = self.run_front("off", True)
        self.assertEqual(rc, 0, out)
        self.assertTrue(out.endswith("kapandı\n"), out)

    def test_off_falls_back_to_front_listen_when_web_unit_is_missing(self):
        self.front_on()
        self.web.unlink()
        alt = "127.0.0.1:9000"
        self.front.write_text('ExecStart="/x y/copsd" --listen 127.0.0.1:9000 --upstream y\n')
        del self.w.owners[L]
        self.w.owners[alt] = unit(f.FRONT_UNIT_NAME)
        self.w.effects = [("disable --now claudeops-front.service", alt, ("none",)),
                          ("restart claudeops-web.service", alt, unit(f.WEB_UNIT_NAME))]
        rc, out = self.run_front("off", True)
        self.assertEqual(rc, 0, out)
        self.assertTrue(out.endswith("kapandı\n"), out)

    def test_web_addr_follows_web_unit_flags(self):
        a = lambda t: (lambda r: f._fmt(r) if r else None)(f._web_addr(t))      # noqa: E731
        self.assertEqual(a(LIVE), "127.0.0.1:8765")
        self.assertEqual(a("ExecStart=/x -m claudeops web --port 9001 --host 0.0.0.0"), "127.0.0.1:9001")
        self.assertEqual(a("ExecStart=/bin/bash -ic 'python3 -m claudeops web --host=127.0.0.2 --port=9002'"), "127.0.0.2:9002")
        self.assertIsNone(a("ExecStart=/x web --port abc"))
        self.assertIsNone(a("[Service]\n"))

    def test_atomic_write_snapshot_restore_roundtrip(self):
        p = self.root / "u.service"
        self.assertIsNone(f._snapshot(p))
        f._atomic_write(p, b"a")
        p.chmod(0o640)
        snap = f._snapshot(p)
        self.assertEqual(snap, (b"a", 0o640))
        f._atomic_write(p, b"b")
        f._restore(p, snap)
        self.assertEqual((p.read_bytes(), p.stat().st_mode & 0o777), (b"a", 0o640))
        f._restore(p, None)
        self.assertFalse(p.exists())
        f._restore(p, None)
        d = self.root / "d"; d.mkdir(); (d / "x").write_text("1")
        with self.assertRaises(OSError):
            f._atomic_write(d, b"z")
        self.assertEqual(sorted(x for x in os.listdir(self.root) if x.startswith(".")), [])


class P10WebAddrAbbrevAndDropins(Env):
    """10: `off` web adresini argparse kısaltmalarından ve ExecStart'ı ezen drop-in'lerden de okusun."""

    def addr(self, text):
        r = f._web_addr(text)
        return f._fmt(r) if r else None

    def test_argparse_abbreviations(self):
        self.assertEqual(self.addr("ExecStart=/x web --po 9001"), "127.0.0.1:9001")
        self.assertEqual(self.addr("ExecStart=/x web --por=9002 --ho 127.0.0.3"), "127.0.0.3:9002")
        self.assertEqual(self.addr("ExecStart=/x web --hos=127.0.0.4"), "127.0.0.4:8765")
        for amb in ("--p 9001", "--p=9001", "--h 127.0.0.3"):       # argparse "ambiguous option": birim açılmaz
            self.assertIsNone(self.addr(f"ExecStart=/x web {amb}"), amb)

    def test_option_list_matches_web_parser(self):
        import argparse
        from claudeops.commands import web
        p = argparse.ArgumentParser()
        sub = p.add_subparsers()
        web.register(sub)
        opts = {o for a in sub.choices["web"]._actions for o in a.option_strings if o.startswith("--")}
        self.assertEqual(set(f._WEB_LONG_OPTS), opts)

    def test_last_execstart_wins_and_empty_resets(self):
        self.assertEqual(self.addr(LIVE + "[Service]\nExecStart=\nExecStart=/x web --port 9003\n"), "127.0.0.1:9003")
        self.assertIsNone(self.addr(LIVE + "[Service]\nExecStart=\n"))

    def off_with(self, files, port):
        self.front_on()
        for name, body in files.items():
            (self.dropin.parent / name).write_bytes(body)
        alt = f"127.0.0.1:{port}"
        self.w.owners[alt] = unit(f.FRONT_UNIT_NAME)
        self.w.effects = [("disable --now claudeops-front.service", alt, ("none",)),
                          ("restart claudeops-web.service", alt, unit(f.WEB_UNIT_NAME))]
        rc, out = self.run_front("off", True)
        self.assertEqual(rc, 0, out)
        self.assertTrue(out.endswith("kapandı\n"), out)

    def test_off_follows_overriding_dropins_in_name_order(self):
        ex = lambda p: f"[Service]\nExecStart=\nExecStart=/x web --port {p}\n".encode()
        self.off_with({"b.conf": ex(9005), "a.conf": ex(9004), "z.conf.bak": ex(9006),
                       "env.conf": b"[Service]\nEnvironment=A=1\n"}, 9005)

    def test_off_ignores_front_dropin_and_falls_back_on_unreadable_dropin(self):
        self.front.write_text("x")
        self.off_with({"bozuk.conf": b"\xff"}, 8765)


class P11OnUsesEffectiveExecStart(Env):
    """`on` iç port drop-in'ini web biriminin GEÇERLİ ExecStart'ından üretir (`off` ile aynı kaynak)."""

    def other(self, name, body):
        self.dropin.parent.mkdir(parents=True, exist_ok=True)
        (self.dropin.parent / name).write_bytes(body if isinstance(body, bytes) else body.encode())

    def test_earlier_dropin_override_is_the_base_of_front_dropin(self):
        self.web_outside()
        self.other("enterprise.conf", "[Service]\nExecStart=\nExecStart=/opt/py -m claudeops web\n")
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 0, out)
        self.assertEqual(self.dropin.read_text(),
                         "[Service]\nExecStart=\nExecStart=/opt/py -m claudeops web --host 127.0.0.1 --port 28765\n")

    def test_blockers_change_nothing(self):
        cases = (("zz.conf", "[Service]\nExecStart=\nExecStart=/z -m claudeops web\n", "zz.conf"),
                 ("a.conf", "[Service]\nExecStart=\n", "tanınmadı"),
                 ("a.conf", b"\xff", "drop-in'leri okunamadı"))
        for name, body, want in cases:
            self.other(name, body)
            rc, out = self.run_front("on", True)
            self.assertEqual(rc, 1, f"{name}: {out}")
            self.assertIn(want, out)
            self.assertEqual(self.w.calls, [])
            self.assertFalse(self.front.exists() or self.dropin.exists())
            (self.dropin.parent / name).unlink()

    def test_spaced_and_indented_execstart_is_seen(self):
        """systemd satır başındaki ve `=` çevresindeki boşluğu yok sayar; ön kapı da görsün."""
        for line in ("ExecStart =", "  ExecStart=", "\tExecStart \t= "):
            with self.subTest(line=line):
                self.other("zz.conf", f"[Service]\n{line.rstrip()}\n{line}/z -m claudeops web\n")
                rc, out = self.run_front("on", True)
                self.assertEqual(rc, 1, out)
                self.assertIn("zz.conf", out)
                self.assertEqual(self.w.calls, [])
                (self.dropin.parent / "zz.conf").unlink()
        a = f._web_addr(LIVE + "[Service]\n ExecStart =\n\tExecStart = /x web --port 9003\n")
        self.assertEqual(a[1], 9003)
        self.front.write_text("[Service]\n  ExecStart = /x/copsd --listen 127.0.0.1:9000 --upstream y\n")
        self.assertEqual(f._front_listen("yedek:1"), "127.0.0.1:9000")
        self.assertIsNone(f.web_execstart("#ExecStart=a\n; ExecStart=b\nExecStartPre=c\n"))

    def test_backslash_continued_execstart(self):
        """systemd: satır sonundaki `\` sonraki satırı boşlukla ekler; aradaki yorum atlanır."""
        unit = "[Service]\nExecStart=/x \\\n# not\n  claudeops web \\\n\t--port 9003\n"
        self.assertEqual(f.web_execstart(unit), "/x claudeops web --port 9003")
        self.assertEqual(f._effective_execstart(unit), "/x claudeops web --port 9003")
        # yorum satırındaki `\` sonraki satırı yutmaz
        self.assertEqual(f.web_execstart("# a \\\nExecStart=y\n"), "y")

    def test_later_dropin_without_execstart_is_fine(self):
        self.other("zz.conf", "[Service]\nEnvironment=A=1\n")
        rc, out = self.run_front("on")
        self.assertEqual(rc, 0, out)


class P12SystemdUnitPaths(Env):
    """`on`/`off` yalnız kullanıcı drop-in dizinini değil systemd'nin bildirdiği birim yollarını okur."""

    def ext(self, rel, body):
        p = self.root / "etc" / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(body)
        return str(p)

    ES = "[Service]\nExecStart=\nExecStart=/z -m claudeops web{}\n"

    def assert_blocked(self, want):
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 1, out)
        self.assertIn(want, out)
        self.assertEqual(self.w.calls, [])
        self.assertFalse(self.front.exists() or self.dropin.exists())

    def test_later_outside_dropin_blocks(self):
        self.w.units = (str(self.web), [self.ext("service.d/zz.conf", self.ES.format(""))])
        self.assert_blocked("zz.conf")

    def test_earlier_outside_dropin_is_the_base(self):
        self.web_outside()
        self.w.units = (str(self.web), [self.ext("service.d/aa.conf", self.ES.format(""))])
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 0, out)
        self.assertIn("ExecStart=/z -m claudeops web --host 127.0.0.1 --port 28765\n", self.dropin.read_text())

    def test_user_dropin_shadows_same_name_outside(self):
        self.web_outside()
        self.w.units = (str(self.web), [self.ext("d/aa.conf", "[Service]\nExecStart=\n")])
        self.dropin.parent.mkdir(parents=True)
        (self.dropin.parent / "aa.conf").write_text(self.ES.format(""))
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 0, out)
        self.assertIn("ExecStart=/z ", self.dropin.read_text())

    def test_control_dir_wins_over_user_dir(self):
        self.w.units = (str(self.web), [self.ext("user.control/claudeops-web.service.d/aa.conf", "[Service]\nExecStart=\n")])
        self.dropin.parent.mkdir(parents=True)
        (self.dropin.parent / "aa.conf").write_text(self.ES.format(""))
        self.assert_blocked("tanınmadı")

    def test_front_conf_elsewhere(self):
        self.w.units = (str(self.web), [self.ext("user.control/claudeops-web.service.d/front.conf", self.ES.format(""))])
        self.assert_blocked("front.conf sonrasındaki drop-in ExecStart= atıyor")
        self.web_outside()
        self.w.units = (str(self.web), [self.ext("d/front.conf", self.ES.format(""))])   # bizimki bunu ezer
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("/z ", self.dropin.read_text())

    def test_main_unit_outside_user_dir(self):
        self.web_outside()
        self.web.unlink()
        self.w.units = (self.ext("claudeops-web.service", "[Service]\nExecStart=/e -m claudeops web\n"), [])
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 0, out)
        self.assertIn("ExecStart=/e -m claudeops web --host", self.dropin.read_text())

    def test_deleted_but_not_reloaded_dropin_is_skipped(self):
        self.w.units = (str(self.web), [str(self.root / "etc" / "yok.conf")])
        rc, out = self.run_front("on")
        self.assertEqual(rc, 0, out)

    def test_query_error_blocks_on_but_not_off(self):
        self.w.units = "çıkış 1"
        self.assert_blocked("claudeops-web.service birim yolları okunamadı: çıkış 1")
        self.front_on()
        rc, out = self.run_front("off", True)
        self.assertEqual(rc, 0, out)

    def test_off_reads_outside_dropin_address(self):
        self.front_on()
        self.w.units = (str(self.web), [self.ext("d/aa.conf", self.ES.format(" --port 9004"))])
        self.w.effects[2] = ("restart claudeops-web.service", "127.0.0.1:9004", unit(f.WEB_UNIT_NAME))
        rc, out = self.run_front("off", True)
        self.assertEqual(rc, 0, out)

    def test_show_output_is_parsed(self):
        out = b"FragmentPath=/a/w.service\nDropInPaths=/a/x.conf /b/y.conf\n"
        done = SimpleNamespace(returncode=0, stdout=out)
        with mock.patch.object(f.subprocess, "run", return_value=done) as run:
            self.assertEqual(REAL_UNIT_PATHS(), ("/a/w.service", ["/a/x.conf", "/b/y.conf"]))
        self.assertEqual(run.call_args[0][0], ["systemctl", "--user", "show", "claudeops-web.service",
                                              "-p", "FragmentPath", "-p", "DropInPaths"])
        for bad in (dict(return_value=SimpleNamespace(returncode=1, stdout=b"")), dict(side_effect=OSError("x"))):
            with mock.patch.object(f.subprocess, "run", **bad), self.assertRaises(f._ScError):
                REAL_UNIT_PATHS()


class P9SlowWebAndSymlinkUnits(Env):
    """9 (rs/cli kapı notu): web yeniden başlatılırken `front_up` yetmez; sembolik bağlı birim dosyası düz dosyaya dönmesin."""

    def test_slow_web_restart_is_waited_with_web_up(self):
        self.web_outside()
        seen = []

        def slow(hp):
            if hp == I:
                seen.append(time.monotonic())
                if seen[-1] - seen[0] < 0.2:
                    return ("none",)
            return self.w.owner(hp)
        with mock.patch.object(f, "_port_owner", slow), mock.patch.dict(f._TIMING, {"web_up": 3.0}):
            rc, out = self.run_front("on", True)
        self.assertEqual(rc, 0, out)

    def _link(self, p, name):
        p.parent.mkdir(parents=True, exist_ok=True)
        target = self.root / name
        target.write_text(p.read_text() if p.exists() else "bagli icerik\n")
        if p.exists():
            p.unlink()
        p.symlink_to(target)
        return target

    def test_on_refuses_symlinked_unit_files(self):
        for p, name in ((self.front, "front-hedef"), (self.dropin, "dropin-hedef")):
            target = self._link(p, name)
            rc, out = self.run_front("on", True)
            self.assertEqual(rc, 1, out)
            self.assertIn(f"birim dosyası sembolik bağ: {p} (", out)
            self.assertTrue(p.is_symlink())
            self.assertEqual(target.read_text(), "bagli icerik\n")
            self.assertEqual(self.w.calls, [])
            p.unlink()

    def test_off_rollback_restores_symlink(self):
        self.front_on()
        target = self._link(self.dropin, "dropin-hedef")
        self.w.fail_always["restart claudeops-web.service"] = 3
        rc, out = self.run_front("off", True)
        self.assertEqual(rc, 3, out)
        self.assertTrue(self.dropin.is_symlink(), out)
        self.assertEqual(os.readlink(self.dropin), str(target))
        self.assertEqual(target.read_text(), "eski drop-in\n")
        self.assertIn(f"geri yaz: {self.dropin} (önceki sembolik bağ): tamam", out)


class P4RestartRunningFront(Env):
    """4: çalışan ön kapıda yalnız `enable --now` vardı; değişen birim (ör. yeni `--upstream`) uygulanmıyordu."""

    def test_on_restarts_an_already_running_front_so_the_new_unit_applies(self):
        self.web_outside()
        self.w.front_active = self.w.front_enabled = True
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 0, out)
        self.assertEqual(self.w.calls, ["daemon-reload", "restart claudeops-web.service",
                                        "enable --now claudeops-front.service", "restart claudeops-front.service"])

    def test_restart_failure_is_rolled_back_with_old_unit(self):
        self.web_outside()
        self.front.write_text("eski birim\n")
        self.w.front_active = self.w.front_enabled = True
        self.w.fail["restart claudeops-front.service"] = 1
        rc, out = self.run_front("on", True)
        self.assertEqual(rc, 1, out)
        self.assertIn("HATA: systemctl --user restart claudeops-front.service\n", out)
        self.assertEqual(self.front.read_text(), "eski birim\n")
        self.assertEqual(self.w.calls[4:], ["daemon-reload", "restart claudeops-web.service", "restart claudeops-front.service"])


if __name__ == "__main__":
    unittest.main()
