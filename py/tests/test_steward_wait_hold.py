"""29 Kas sahip şikâyeti: onay kutusunda bekleyen oturum kapatılıyordu. claude süreç kaydındaki BOŞ OLMAYAN her `waitingFor`
planlayıcıda "kapatma/yeniden açma" demektir; 10 dk'yı aşan bekleyiş sahibe bir kez bildirilir. SAF planlayıcı; oturum yok."""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import steward as sw, steward_keepwarm as skw, steward_nowork as snw  # noqa: E402

NOW = 1_800_000_000.0
WAIT = "permission prompt"


def view(name="p", waiting=WAIT, **kw):
    base = dict(running=True, cwd="/w", cli="claude", busy=False, tmux=True, history_size=100, started_at=1000.0,
                last_activity=NOW - 3600, waiting_for=waiting, waiting_since=NOW - 120 if waiting else 0.0)
    base.update(kw)
    return sw.SessionView(name=name, **base)


def cfg(**kw):
    c = sw.Config(enabled=True)
    for k, v in kw.items():
        setattr(c, k, v)
    return c


PROJ = {"p": sw.Project(name="p", phase="planned")}
CLOSING = ("handover", "stop", "respawn", "idle_close")


def tick(v, state=None, c=None, projects=PROJ, now=NOW):
    return sw.plan_tick([v], projects, state or {}, c or cfg(), now, [], [])


def closing(actions, name="p"):
    return [a.kind for a in actions if a.name == name and a.kind in CLOSING]


class HandoverPending(unittest.TestCase):
    """Devir gönderildi, sonra onay kutusu çıktı: süre dolsa da kapatma/yeniden açma yok."""

    def check(self, state, v=None):
        v = v or view()
        acts, st = tick(v, state)
        self.assertEqual(closing(acts), [])
        self.assertIn(v.name, st["ho_pending"])
        return acts, st

    def test_expired_grace_does_not_respawn(self):
        acts, st = self.check({"ho_pending": {"p": NOW - 3600}})
        self.assertEqual([(a.kind, a.reason) for a in acts if a.name == "p" and a.kind == "handover_deferred"],
                         [("handover_deferred", "waiting_for")])
        self.assertEqual(st["ho_pending"]["p"], NOW)          # kutu kapanınca süre yeniden işler
        acts2, _ = tick(view(), st, now=NOW + 60)
        self.assertEqual([a.kind for a in acts2 if a.kind == "handover_deferred"], [])      # bir kez kaydedilir

    def test_dialog_closed_restarts_grace_then_respawns(self):
        _, st = self.check({"ho_pending": {"p": NOW - 3600}})
        acts, _ = tick(view(waiting=""), st, now=NOW + 60)
        self.assertEqual(closing(acts), [])
        acts, _ = tick(view(waiting=""), st, now=NOW + cfg().ho_grace_minutes * 60 + 60)
        self.assertEqual(closing(acts), ["respawn"])

    def test_ready_marker_does_not_respawn(self):
        self.check({"ho_pending": {"p": NOW - 3600}}, view(last_assistant="READY FOR HANDOVER"))

    def test_done_close_does_not_stop(self):
        self.check({"ho_pending": {"p": NOW - 3600}, "ho_close": {"p": "p"}})

    def test_any_non_empty_waiting_value_holds(self):
        for w in ("permission prompt", "dialog open", "input needed", "waiting", "yeni bir tür"):
            with self.subTest(w=w):
                self.check({"ho_pending": {"p": NOW - 3600}}, view(waiting=w))


class OtherClosers(unittest.TestCase):
    def test_threshold_handover_is_deferred_even_over_force_limits(self):
        v = view(context_tokens=10_000_000)
        self.assertEqual(sw.handover_defer_decision(v, cfg(), NOW, NOW - 10 ** 6, 10_000_000, 1000), ("defer", "waiting_for"))
        self.assertEqual(sw.handover_defer_decision(view(waiting=""), cfg(), NOW, None, 10_000_000, 1000)[0], "go")

    def test_done_phase_close_waits(self):
        projects = {"p": sw.Project(name="p", phase="paused")}
        acts, st = tick(view(), {"pause_close": {"p": NOW - 60}}, projects=projects)
        self.assertEqual(closing(acts), [])
        self.assertIn("p", st["pause_close"])

    def test_done_confirmed_does_not_stop_or_hand_over(self):
        v = view(last_assistant="STEWARD-DONE-CONFIRMED: abc1234 kalan açık iş 0, kanıt")
        acts, st = tick(v, c=cfg(done_handover=False))
        self.assertEqual(closing(acts), [])
        self.assertIn("p", st.get("pause_close") or {})

    def test_slot_pressure_idle_stop_skips_waiting(self):
        projects = {"p": sw.Project(name="p", phase="planned"), "q": sw.Project(name="q", phase="planned")}
        c = cfg(max_active=1, stop_idle_minutes=10)
        acts, _ = tick(view(), c=c, projects=projects)
        self.assertEqual(closing(acts), [])
        acts, _ = tick(view(waiting=""), c=c, projects=projects)
        self.assertIn("stop", closing(acts))

    def test_shutdown_sends_nothing_and_never_stops(self):
        c = cfg()
        acts, sd, _ = sw.plan_shutdown([view()], PROJ, {}, c, NOW)
        self.assertEqual(closing(acts), [])
        sd = {"started": NOW - 60, "init": True, "items": {"p": {"stage": "ho", "at": NOW - 60, "ho_at": NOW - 60}}}
        v = view(last_assistant="READY FOR HANDOVER", last_activity=NOW - 30)
        acts, sd2, _ = sw.plan_shutdown([v], PROJ, sd, c, NOW)
        self.assertEqual(closing(acts), [])
        self.assertEqual(sd2["items"]["p"]["stage"], "ho")
        acts, sd3, _ = sw.plan_shutdown([v], PROJ, sd, c, NOW + sw.SHUTDOWN_HO_MAX_SECONDS)
        self.assertEqual((closing(acts), sd3["items"]["p"]["stage"]), ([], "ho_timeout"))      # açık bırakılır

    def test_no_work_close_and_keepwarm_skip_waiting(self):
        c = cfg(no_work_close="act", keepwarm="act")
        txt = "bitti\nSTEWARD-NEXT: yok"
        ctx = {"open_q": [], "answer_pending": [], "review": {}, "jobs": []}
        res = snw.check_session(view(last_assistant=txt), PROJ["p"], {}, c, NOW, lambda _p: 0, ctx)
        self.assertEqual((res["close"], res["why"]), (False, "no_question"))
        self.assertTrue(snw.check_session(view(waiting="", last_assistant=txt), PROJ["p"], {}, c, NOW, lambda _p: 0, ctx)["close"])
        v = view(last_activity=NOW - 54 * 60, context_tokens=300_000)
        self.assertEqual(skw.plan_keepwarm([v], PROJ, {}, c, NOW, [], open_work=lambda _p: 2)[0], [])


class OwnerNotice(unittest.TestCase):
    def notices(self, v, state=None, now=NOW, **kw):
        acts, st = tick(v, state, now=now, **kw)
        return [a for a in acts if a.kind == "wait_notice"], st

    def test_one_notice_after_ten_minutes(self):
        young, st = self.notices(view(waiting_since=NOW - sw.WAIT_NOTICE_SECONDS + 1))
        self.assertEqual(young, [])
        v = view(waiting_since=NOW - sw.WAIT_NOTICE_SECONDS)
        got, st = self.notices(v, st)
        self.assertEqual([(a.name, a.reason, a.payload["minutes"]) for a in got], [("p", WAIT, 10)])
        self.assertEqual(self.notices(v, st, now=NOW + 3600)[0], [])

    def test_new_episode_notifies_again_and_state_is_cleared(self):
        old = view(waiting_since=NOW - 3600)
        _, st = self.notices(old)
        _, st = self.notices(view(waiting=""), st)
        self.assertNotIn("wait_notice", st)
        got, _ = self.notices(view(waiting_since=NOW - 700), st)
        self.assertEqual(len(got), 1)

    def test_unknown_start_is_counted_from_first_sight(self):
        v = view(waiting_since=0.0)
        got, st = self.notices(v)
        self.assertEqual(got, [])
        got, _ = self.notices(v, st, now=NOW + sw.WAIT_NOTICE_SECONDS)
        self.assertEqual(len(got), 1)

    def test_unmanaged_session_is_not_reported(self):
        self.assertEqual(self.notices(view(name="sahibin-oturumu", waiting_since=NOW - 3600))[0], [])

    def test_observe_mode_still_notifies(self):
        got, _ = self.notices(view(waiting_since=NOW - 3600), c=cfg(mode="observe"))
        self.assertEqual(len(got), 1)
        self.assertNotIn("wait_notice", sw.OBSERVE_SKIPPED)


if __name__ == "__main__":
    unittest.main()
