//! C8a sendflow paritesi: `fixtures/c8a/web_steward.<işlev>.jsonl.gz` (`parity/c8a_sendflow.py` GERÇEK `web_steward`
//! işlevlerinden üretir; gözlemler GERÇEK `input_box`/`strip_ansi` ile kurulur, eylem günlüğü Python'un çağrı sırasıdır).
use crate::harness::run_c8a;
use cops_steward_core::sendflow::*;
use serde_json::{json, Map, Value};

/// py: web_steward.DELIVERY_VERIFY_POLLS, web_steward.UCLI_BOX_POLLS, web_steward.SEND_FAIL_ALERT
#[test]
fn sendflow_constants_match_python() {
    run_c8a("web_steward.sendflow_consts", |_| {
        json!({
            "DELIVERY_VERIFY_POLLS": DELIVERY_VERIFY_POLLS, "DELIVERY_VERIFY_DELAY": DELIVERY_VERIFY_DELAY,
            "DELIVERY_MAX_ENTERS": DELIVERY_MAX_ENTERS, "DELIVERY_NUDGE_DELAY": DELIVERY_NUDGE_DELAY,
            "DELIVERY_MAX_RESENDS": DELIVERY_MAX_RESENDS, "UCLI_BOX_CHECK_DELAY": UCLI_BOX_CHECK_DELAY,
            "UCLI_BOX_POLLS": UCLI_BOX_POLLS, "UCLI_BOX_EMPTY_OK": UCLI_BOX_EMPTY_OK,
            "UCLI_BOX_MAX_ENTERS": UCLI_BOX_MAX_ENTERS, "UCLI_SHORTEN_CHARS": UCLI_SHORTEN_CHARS,
            "UCLI_STUCK_ASK_AFTER": UCLI_STUCK_ASK_AFTER, "DIALOG_NOTIFY_SECONDS": DIALOG_NOTIFY_SECONDS,
            "SEND_FAIL_ALERT": SEND_FAIL_ALERT,
        })
    });
}

/// Python çağıranını (`_send_verified`) taklit eden sürücü: eylem günlüğü `["cap"] ["send"] ["sleep", sn] ["raw", tuş]`.
///
/// py: web_steward._send_verified
#[test]
fn send_verified_vectors() {
    run_c8a("web_steward._send_verified", |c| {
        let cli: String = c.str("cli");
        let msg: String = c.str("message_stripped");
        let caps: Vec<PaneObs> = c.arg("caps");
        let oks: Vec<bool> = c.arg("send_oks");
        let (mut ci, mut si) = (0usize, 0usize);
        let mut log: Vec<Value> = vec![json!(["cap"])];
        let mut sv = SendVerify::new(&cli, &msg, &caps[ci]);
        ci += 1;
        log.push(json!(["send"]));
        let ok = oks[si];
        si += 1;
        let mut res = match sv.after_send(ok) {
            Step::Done(d) => Some(d),
            _ => None,
        };
        while res.is_none() && sv.polling() {
            log.push(json!(["sleep", DELIVERY_VERIFY_DELAY]));
            log.push(json!(["cap"]));
            let obs = &caps[ci];
            ci += 1;
            match sv.observe(obs) {
                Step::Wait => {}
                Step::Enter { nudge } => {
                    if nudge {
                        log.push(json!(["raw", " "]));
                        log.push(json!(["sleep", DELIVERY_NUDGE_DELAY]));
                    }
                    log.push(json!(["raw", "\r"]));
                }
                Step::Resend => {
                    log.push(json!(["send"]));
                    let ok = oks[si];
                    si += 1;
                    if !ok {
                        res = Some(Delivery::Failed);
                    }
                }
                Step::Done(d) => res = Some(d),
            }
        }
        assert_eq!((ci, si), (caps.len(), oks.len()), "tüketilen gözlem/gönderim sayısı");
        json!({"result": res.unwrap_or(Delivery::Failed).as_str(), "log": log})
    });
}

/// py: web_steward._ucli_box_text
#[test]
fn ucli_box_text_vectors() {
    run_c8a("web_steward._ucli_box_text", |c| json!(ucli_box_text(&c.str("capture"))));
}

/// py: web_steward._ucli_box_recheck
#[test]
fn ucli_box_recheck_vectors() {
    run_c8a("web_steward._ucli_box_recheck", |c| {
        let caps: Vec<String> = c.arg("caps");
        let mut rc = UcliRecheck::new();
        let mut log: Vec<Value> = Vec::new();
        let mut i = 0usize;
        let mut out = None;
        while rc.polling() {
            log.push(json!(["sleep", UCLI_BOX_CHECK_DELAY]));
            log.push(json!(["cap"]));
            let step = rc.observe(&caps[i]);
            i += 1;
            match step {
                UcliStep::Wait => {}
                UcliStep::Enter => log.push(json!(["raw", "\r"])),
                UcliStep::Done(o) => {
                    out = Some(o);
                    break;
                }
            }
        }
        assert_eq!(i, caps.len(), "tüketilen capture sayısı");
        let o = out.unwrap_or_else(|| rc.finish());
        json!({"stuck": o.stuck, "log": log, "event": o.event.map(|e| json!({"left": e.left, "enters": e.enters}))})
    });
}

/// py: web_steward.ucli_shorten_text
#[test]
fn ucli_shorten_text_vectors() {
    run_c8a("web_steward.ucli_shorten_text", |c| json!(ucli_shorten_text(&c.str("text"))));
}

/// py: web_steward._ucli_stuck_update
#[test]
fn ucli_stuck_update_vectors() {
    run_c8a("web_steward._ucli_stuck_update", |c| {
        let ops: Vec<(String, bool, f64)> = c.arg("ops");
        let mut st = UcliStuck::new();
        let res: Vec<&str> = ops.iter().map(|(n, s, t)| st.update(n, *s, *t)).collect();
        json!({"res": res, "state": st.snapshot()})
    });
}

fn with_ev(ev: &str, fields: Map<String, Value>) -> Value {
    let mut e = Map::new();
    e.insert("ev".into(), json!(ev));
    e.extend(fields);
    Value::Object(e)
}

/// `_send`in ucli yolu: metin seçimi, `_note_send_result`, `_ucli_stuck_update` + "ask" bildirimi.
///
/// py: web_steward._send
#[test]
fn ucli_send_vectors() {
    run_c8a("web_steward._ucli_send", |c| {
        let ops: Vec<(String, String, bool, bool, f64)> = c.arg("ops");
        let lang: String = c.str("lang");
        let (mut us, mut ss) = (UcliStuck::new(), SendState::new());
        let mut outs = Vec::new();
        for (name, text, ok, stuck, now) in &ops {
            let sent = send_text("ucli", us.count(name), text);
            let alert = ss.note_send_result(name, *ok, if *ok { "" } else { "send failed" }, *now);
            let events: Vec<Value> = alert.iter().map(|a| with_ev("send_failed_streak", a.event())).collect();
            let texts: Vec<String> = alert.iter().map(|a| a.text(&lang)).collect();
            let mut asked = Value::Null;
            if *ok && us.update(name, *stuck, *now) == "ask" {
                asked = json!(ucli_stuck_ask_text(name));
            }
            outs.push(json!({"sent": sent, "asked": asked, "events": events, "texts": texts}));
        }
        json!({"ops": outs, "ucli": us.snapshot(), "fails": ss.fails_snapshot()})
    });
}

/// py: web_steward._box_has_typed_input
#[test]
fn box_has_typed_input_vectors() {
    run_c8a("web_steward._box_has_typed_input", |c| {
        if c.arg::<bool>("raises") {
            return json!(false); // Python `except Exception: return False` (G/Ç istisnası çağıranda)
        }
        json!(box_has_typed_input(&c.str("cli"), &c.str("ucli_box_text"), c.opt::<bool>("typed")))
    });
}

/// `_note_send_result`, `_recover_dialog` (trust-kabul dışı dal), `_send_fail_result`, `_DIALOG_STUCK.pop`.
///
/// py: web_steward._note_send_result, web_steward._recover_dialog, web_steward._send_fail_result
#[test]
fn send_state_vectors() {
    run_c8a("web_steward._send_state", |c| {
        let ops: Vec<Vec<Value>> = c.arg("ops");
        let lang: String = c.str("lang");
        let mut st = SendState::new();
        let mut outs = Vec::new();
        for op in &ops {
            let name = op[1].as_str().expect("ad");
            let out = match op[0].as_str().expect("işlem") {
                "note" => {
                    let a = st.note_send_result(
                        name,
                        op[2].as_bool().expect("ok"),
                        op[3].as_str().expect("hata"),
                        op[4].as_f64().expect("now"),
                    );
                    json!({
                        "events": a.iter().map(|a| with_ev("send_failed_streak", a.event())).collect::<Vec<_>>(),
                        "texts": a.iter().map(|a| a.text(&lang)).collect::<Vec<_>>(),
                    })
                }
                "dialog" => {
                    let b = st.dialog_blocked(
                        name,
                        op[2].as_str().expect("tür"),
                        op[3].as_str().expect("baş"),
                        op[4].as_f64().expect("now"),
                    );
                    json!({
                        "diag": b.diag_head,
                        "events": b.alert.iter().map(|a| with_ev("dialog_stuck", a.event())).collect::<Vec<_>>(),
                        "texts": b.alert.iter().map(|a| a.text(&lang)).collect::<Vec<_>>(),
                    })
                }
                "clear" => {
                    st.dialog_clear(name);
                    json!({})
                }
                _ => Value::Object(st.send_fail_result(name)),
            };
            outs.push(out);
        }
        json!({"ops": outs, "dialog": st.dialog_snapshot(), "fails": st.fails_snapshot()})
    });
}
