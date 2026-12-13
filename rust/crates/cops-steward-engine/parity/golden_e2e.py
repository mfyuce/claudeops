#!/usr/bin/env python3
"""C8b dilim 4: `fixtures/golden_e2e.json` = altın senaryonun (`py/tests/steward_golden_tick.json` girdileri) GERÇEK
`tick_once` çıktısı, ama görünümler gerçek `_collect_views` gibi `blueprint` TÜRETİR (`world.project_key` + `derived_of`);
altın dosyanın kendisi `_view` sahtelerini kullandığı için `ncs20261019` gibi tarihli oturumları proje oturumu saymaz.
Kullanım: `python3 -I parity/golden_e2e.py` (ağ ve `~/.claude` yok, `env.isolate`)."""
import dataclasses, json, os, site, sys, unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
CORE = os.path.join(HERE, "../../cops-steward-core/parity")
sys.dont_write_bytecode = True
sys.path.insert(0, CORE)
import env  # noqa: E402
env.isolate()
sys.path.insert(0, os.path.join(env.PY, "tests"))
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
sys.argv = ["python3 -m unittest"]
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402
import test_steward_multi as tm  # noqa: E402
from steward_testlib import _Tmp  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/golden_e2e.json")
STRIP = ("loop_guard", "outcome_pending", "no_work_close", "no_work_report")


def views_of(cfg, step):
    vs = tm._golden_views(step)
    world = sw.world_for(cfg.sid, sw.ownership_index(fresh=True), cfg.brain_name)
    for v in vs:
        if not v.blueprint:
            key = world.project_key(v.name)
            if key and key != v.name and ws._derived_of(v.name, key):
                v.blueprint = key
    return vs


class Gen(_Tmp):
    def test_generate(self):
        ws._reset_contexts()
        out = []
        for ck in tm.GOLDEN_CFGS:
            cfg = dataclasses.replace(tm._cfg(**ck), mode="act")
            sw.save_projects(tm._golden_projects())
            sw.save_questions(tm._golden_questions())
            sw.save_ideas(tm._golden_ideas())
            sw.save_state({"ho_pending": {"oldgone": tm.T0 - 99999}})
            for step in range(3):
                now = tm.T0 + step * 1200
                got = []
                with mock.patch.object(ws, "steward_config", lambda sid="default": cfg), \
                        mock.patch.object(ws, "_collect_views", lambda c, s=step: views_of(cfg, s)), \
                        mock.patch.object(ws, "_apply", lambda a, c, p, w=None: got.append(a) or {"ok": True}), \
                        mock.patch.object(ws, "maybe_pending_digest", lambda c, n: False), \
                        mock.patch.object(ws, "_maintain_owned", lambda v, p, w, *a: w), \
                        mock.patch.object(ws.web_ws, "notify_status_changed", lambda: None), \
                        mock.patch.object(ws.time, "time", lambda: now):
                    res = ws.tick_once("manual", cards=False)
                self.assertTrue(res["ok"], res)
                st = {k: v for k, v in sw.load_state().items() if k not in STRIP}
                out.append(tm._ser(got, st))
        with open(OUT, "w", encoding="utf-8") as f:
            json.dump(out, f, ensure_ascii=False, indent=1, sort_keys=True)
            f.write("\n")


r = unittest.TextTestRunner(verbosity=0).run(unittest.TestSuite([Gen("test_generate")]))
sys.exit(0 if r.wasSuccessful() else 1)
